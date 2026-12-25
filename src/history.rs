//! Requests sent before.
use crate::sender::Exchange;
use restman_collection::{RequestItem, RequestSpec, Url};
use serde::{Deserialize, Serialize};

/// Older entries are dropped.
const LIMIT: usize = 200;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Entry {
    pub(crate) at: jiff::Timestamp,
    /// The request as it was then, with inherited auth written out.
    pub(crate) item: RequestItem,
    /// None if there was no response.
    pub(crate) status: Option<u16>,
    pub(crate) milliseconds: u64,
}

impl Entry {
    /// The address with variables still in place.
    pub(crate) fn address(&self) -> String {
        match &self.item.request {
            RequestSpec::Url(url) => url.clone(),
            RequestSpec::Full(request) => {
                request.url.as_ref().map(Url::edit_text).unwrap_or_default()
            }
        }
    }

    /// When it was sent, in local time.
    pub(crate) fn time(&self) -> String {
        let at = self.at.to_zoned(jiff::tz::TimeZone::system());
        let today = jiff::Zoned::now().date();
        let format = if at.date() == today {
            "%H:%M"
        } else {
            "%d %b %H:%M"
        };
        at.strftime(format).to_string()
    }
}

/// Newest last.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct History {
    pub(crate) entries: Vec<Entry>,
}

impl History {
    pub(crate) fn add(&mut self, item: RequestItem, exchange: &Exchange) {
        if exchange.skipped {
            return;
        }
        let response = exchange.response.as_ref();
        let time = response.map_or(0, |response| response.timings.total.as_millis());
        self.entries.push(Entry {
            at: jiff::Timestamp::now(),
            item,
            status: response.map(|response| response.status),
            milliseconds: u64::try_from(time).unwrap_or(u64::MAX),
        });
        let excess = self.entries.len().saturating_sub(LIMIT);
        self.entries.drain(..excess);
    }
}
