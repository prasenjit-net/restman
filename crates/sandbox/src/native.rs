//! Functions `js/host.js` needs from Rust.
use rquickjs::{Ctx, Function, Object, Result, TypedArray, function::Opt};
use serde_json::json;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    time::{Duration, Instant},
};
use url::{Position, Url};

/// State shared between the JavaScript callbacks and the loop driving them.
#[derive(Default)]
pub(crate) struct Shared {
    /// Messages from the bridge, oldest first.
    pub(crate) outbox: RefCell<VecDeque<String>>,
    timers: RefCell<Vec<Timer>>,
    next_id: Cell<u32>,
    /// When running JavaScript must be interrupted.
    pub(crate) deadline: Cell<Option<Instant>>,
    pub(crate) interrupted: Cell<bool>,
}

struct Timer {
    id: u32,
    due: Instant,
    every: Option<Duration>,
}

impl Shared {
    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.timers.borrow().iter().map(|timer| timer.due).min()
    }

    /// Take the earliest timer that is due; repeating ones are rescheduled.
    pub(crate) fn take_due(&self, now: Instant) -> Option<u32> {
        let mut timers = self.timers.borrow_mut();
        let index = (0..timers.len())
            .filter(|&index| timers[index].due <= now)
            .min_by_key(|&index| (timers[index].due, timers[index].id))?;
        let id = timers[index].id;
        match timers[index].every {
            Some(every) => timers[index].due = now + every.max(Duration::from_millis(1)),
            None => {
                timers.remove(index);
            }
        }
        Some(id)
    }

    pub(crate) fn clear_timers(&self) {
        self.timers.borrow_mut().clear();
    }

    fn start(&self, delay: f64, repeat: bool) -> u32 {
        let id = self.next_id.get() + 1;
        self.next_id.set(id);
        let delay = Duration::from_secs_f64(delay / 1000.0);
        self.timers.borrow_mut().push(Timer {
            id,
            due: Instant::now() + delay,
            every: repeat.then_some(delay),
        });
        id
    }

    /// The interrupt handler's verdict.
    pub(crate) fn must_stop(&self) -> bool {
        let stop = self.deadline.get().is_some_and(|at| Instant::now() >= at);
        if stop {
            self.interrupted.set(true);
        }
        stop
    }
}

pub(crate) fn install<'js>(ctx: &Ctx<'js>, shared: &std::rc::Rc<Shared>) -> Result<Object<'js>> {
    let native = Object::new(ctx.clone())?;
    let state = shared.clone();
    native.set(
        "emit",
        Function::new(ctx.clone(), move |message: String| {
            state.outbox.borrow_mut().push_back(message);
        })?,
    )?;
    let state = shared.clone();
    native.set(
        "startTimer",
        Function::new(ctx.clone(), move |delay: f64, repeat: bool| {
            state.start(delay, repeat)
        })?,
    )?;
    let state = shared.clone();
    native.set(
        "stopTimer",
        Function::new(ctx.clone(), move |id: u32| {
            state.timers.borrow_mut().retain(|timer| timer.id != id);
        })?,
    )?;
    native.set("encodeUtf8", Function::new(ctx.clone(), encode_utf8)?)?;
    native.set("decodeUtf8", Function::new(ctx.clone(), decode_utf8)?)?;
    native.set("randomBytes", Function::new(ctx.clone(), random_bytes)?)?;
    native.set("decodeForm", Function::new(ctx.clone(), decode_form)?)?;
    native.set("parseUrl", Function::new(ctx.clone(), parse_url)?)?;
    native.set("changeUrl", Function::new(ctx.clone(), change_url)?)?;
    Ok(native)
}

fn encode_utf8(ctx: Ctx<'_>, text: String) -> Result<TypedArray<'_, u8>> {
    TypedArray::new(ctx, text.into_bytes())
}

fn decode_utf8(bytes: TypedArray<'_, u8>) -> String {
    // SAFETY: no JavaScript runs, and so nothing can resize or detach the
    // buffer, while the slice is borrowed.
    let bytes = unsafe { bytes.as_bytes() };
    String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned()
}

fn random_bytes(ctx: Ctx<'_>, count: usize) -> Result<TypedArray<'_, u8>> {
    let bytes: Vec<u8> = std::iter::repeat_with(|| fastrand::u8(..))
        .take(count)
        .collect();
    TypedArray::new(ctx, bytes)
}

fn decode_form(text: String) -> String {
    // An encoded `=` or `&` cannot be confused with a separator here.
    url::form_urlencoded::parse(text.replace('=', "%3D").as_bytes())
        .next()
        .map(|(key, _)| key.into_owned())
        .unwrap_or_default()
}

fn parse_url(text: String, base: Opt<Option<String>>) -> Option<String> {
    let url = match base.0.flatten() {
        Some(base) => Url::parse(&base).ok()?.join(&text).ok()?,
        None => Url::parse(&text).ok()?,
    };
    Some(parts(&url))
}

/// Set one component as the `URL` class does; invalid values change nothing.
fn change_url(href: String, name: String, value: String) -> Option<String> {
    let mut url = Url::parse(&href).ok()?;
    let optional = |prefix: char| {
        let value = value.strip_prefix(prefix).unwrap_or(&value);
        (!value.is_empty()).then_some(value)
    };
    match name.as_str() {
        "href" => url = Url::parse(&value).ok()?,
        "protocol" => url.set_scheme(value.trim_end_matches(':')).ok()?,
        "username" => url.set_username(&value).ok()?,
        "password" => url
            .set_password(Some(value.as_str()).filter(|value| !value.is_empty()))
            .map(|_| ())
            .ok()?,
        "hostname" => url.set_host(Some(&value)).ok()?,
        "host" => match value.rsplit_once(':') {
            Some((host, port)) if !port.contains(']') => {
                url.set_host(Some(host)).ok()?;
                url.set_port(port.parse().ok()).ok()?;
            }
            _ => url.set_host(Some(&value)).ok()?,
        },
        "port" => url.set_port(value.parse().ok()).ok()?,
        "pathname" => url.set_path(&value),
        "search" => url.set_query(optional('?')),
        "hash" => url.set_fragment(optional('#')),
        _ => return None,
    }
    Some(parts(&url))
}

fn parts(url: &Url) -> String {
    let marked = |mark: &str, value: Option<&str>| match value {
        Some(value) if !value.is_empty() => format!("{mark}{value}"),
        _ => String::new(),
    };
    json!({
        "href": url.as_str(),
        "origin": url.origin().ascii_serialization(),
        "protocol": format!("{}:", url.scheme()),
        "username": url.username(),
        "password": url.password().unwrap_or_default(),
        "host": &url[Position::BeforeHost..Position::AfterPort],
        "hostname": url.host_str().unwrap_or_default(),
        "port": url.port().map(|port| port.to_string()).unwrap_or_default(),
        "pathname": url.path(),
        "search": marked("?", url.query()),
        "hash": marked("#", url.fragment()),
    })
    .to_string()
}
