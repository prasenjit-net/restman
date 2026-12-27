use crate::Behavior;
use restman_collection::{Auth, Collection, Event, Item, RequestItem, RequestSpec};

/// One request to run, with what it inherits from its folders.
#[derive(Clone, Debug)]
pub struct Step<'a> {
    pub item: &'a RequestItem,
    /// Enclosing folder names, outermost first.
    pub folders: Vec<&'a str>,
    /// None when neither the request nor a parent sets any.
    pub auth: Option<&'a Auth>,
    pub behavior: Behavior,
    /// Scripts that apply to this request, outermost first, with the name of
    /// the collection, folder or request each belongs to.
    pub events: Vec<(&'a str, &'a Event)>,
}

impl Step<'_> {
    pub fn name(&self) -> &str {
        self.item.name.as_deref().unwrap_or("Untitled request")
    }
}

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("no folder or request is named \"{0}\"")]
pub struct UnknownFolder(pub String);

/// The requests of a collection in run order, limited to the named folders or
/// requests when any are given. Where several have the same name, `A / B` means
/// the one called `B` in the folder `A`.
pub fn plan<'a>(
    collection: &'a Collection,
    only: &[String],
) -> Result<Vec<Step<'a>>, UnknownFolder> {
    let mut context = Context {
        folders: Vec::new(),
        auth: collection.auth.as_ref(),
        behavior: Behavior::default(),
        events: owned_by(collection.name(), &collection.event).collect(),
        included: only.is_empty(),
    };
    context.behavior.overlay(&collection.extra);
    let mut walk = Walk {
        only,
        seen: vec![false; only.len()],
        steps: Vec::new(),
    };
    walk.visit(&collection.item, &context);
    match walk.seen.iter().position(|seen| !seen) {
        Some(missing) => Err(UnknownFolder(only[missing].clone())),
        None => Ok(walk.steps),
    }
}

/// One request with what it inherits. `item` must be part of `collection`.
pub fn step_for<'a>(collection: &'a Collection, item: &RequestItem) -> Option<Step<'a>> {
    let steps = plan(collection, &[]).ok()?;
    steps.into_iter().find(|step| std::ptr::eq(step.item, item))
}

fn owned_by<'a>(name: &'a str, events: &'a [Event]) -> impl Iterator<Item = (&'a str, &'a Event)> {
    events.iter().map(move |event| (name, event))
}

#[derive(Clone)]
struct Context<'a> {
    folders: Vec<&'a str>,
    auth: Option<&'a Auth>,
    behavior: Behavior,
    events: Vec<(&'a str, &'a Event)>,
    included: bool,
}

struct Walk<'a, 'n> {
    only: &'n [String],
    seen: Vec<bool>,
    steps: Vec<Step<'a>>,
}

impl<'a> Walk<'a, '_> {
    fn visit(&mut self, items: &'a [Item], context: &Context<'a>) {
        for item in items {
            let id = match item {
                Item::Folder(folder) => folder.id.as_deref(),
                Item::Request(request) => request.id.as_deref(),
            };
            let mut included = context.included;
            for (name, seen) in self.only.iter().zip(&mut self.seen) {
                let here = || {
                    let path = context.folders.iter().copied().chain([item.name()]);
                    path.collect::<Vec<_>>().join(" / ")
                };
                if name == item.name()
                    || Some(name.as_str()) == id
                    || name.contains(" / ") && *name == here()
                {
                    *seen = true;
                    included = true;
                }
            }
            match item {
                Item::Folder(folder) => {
                    let mut inner = context.clone();
                    inner.included = included;
                    inner.folders.push(item.name());
                    inner.auth = folder.auth.as_ref().or(context.auth);
                    inner.behavior.overlay(&folder.extra);
                    inner.events.extend(owned_by(item.name(), &folder.event));
                    self.visit(&folder.item, &inner);
                }
                Item::Request(request) if included => {
                    let own_auth = match &request.request {
                        RequestSpec::Full(full) => full.auth.as_ref(),
                        RequestSpec::Url(_) => None,
                    };
                    let mut behavior = context.behavior.clone();
                    behavior.overlay(&request.extra);
                    let mut events = context.events.clone();
                    events.extend(owned_by(item.name(), &request.event));
                    self.steps.push(Step {
                        item: request,
                        folders: context.folders.clone(),
                        auth: own_auth.or(context.auth),
                        behavior,
                        events,
                    });
                }
                Item::Request(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn collection() -> Collection {
        serde_json::from_value(json!({
            "info": {"name": "c", "schema": "s"},
            "auth": {"type": "basic"},
            "protocolProfileBehavior": {"strictSSL": false, "maxRedirects": 3},
            "item": [
                {"name": "Outer", "auth": {"type": "bearer"}, "item": [
                    {"name": "inherits", "request": "u"},
                    {"name": "Inner", "item": [
                        {"name": "own", "id": "own-id",
                         "protocolProfileBehavior": {"strictSSL": true},
                         "request": {"auth": {"type": "noauth"}, "url": "u"}}
                    ]}
                ]},
                {"name": "top", "request": {"auth": null, "url": "u"}}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn requests_inherit_auth_and_settings_from_the_nearest_parent() {
        let collection = collection();
        let steps = plan(&collection, &[]).unwrap();
        let summary: Vec<_> = steps
            .iter()
            .map(|step| {
                (
                    step.name(),
                    step.auth.unwrap().kind.as_str(),
                    step.behavior.strict_ssl,
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("inherits", "bearer", Some(false)),
                ("own", "noauth", Some(true)),
                ("top", "basic", Some(false)),
            ]
        );
        assert_eq!(steps[1].folders, ["Outer", "Inner"]);
        assert_eq!(steps[1].behavior.max_redirects, Some(3));
    }

    #[test]
    fn folders_select_their_subtree_by_name_path_or_id() {
        let collection = collection();
        let names = |only: &[&str]| {
            let only: Vec<_> = only.iter().map(|name| (*name).to_owned()).collect();
            plan(&collection, &only).map(|steps| {
                steps
                    .iter()
                    .map(|step| step.name().to_owned())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(names(&["Outer"]).unwrap(), ["inherits", "own"]);
        assert_eq!(names(&["own-id", "top"]).unwrap(), ["own", "top"]);
        assert_eq!(names(&["Outer / Inner"]).unwrap(), ["own"]);
        assert_eq!(names(&["Outer / Inner / own"]).unwrap(), ["own"]);
        for unknown in ["nope", "Inner / own"] {
            let expected = Err(UnknownFolder(unknown.into()));
            assert_eq!(names(&["Outer", unknown]), expected);
        }
    }
}
