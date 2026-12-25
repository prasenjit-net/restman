//! View state rules, with no egui and no I/O.
use restman_collection::{Auth, Collection, Item, RequestItem, RequestSpec, Url};
use std::collections::HashSet;

/// Position of an item: its index at each level of folders.
pub(crate) type ItemPath = Vec<usize>;

/// An item in one of the open collections; the empty path is the collection.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Place {
    /// The collection's id. No collection has the default, 0.
    pub(crate) collection: u64,
    pub(crate) path: ItemPath,
}

impl Place {
    pub(crate) fn root(collection: u64) -> Self {
        Self::new(collection, ItemPath::new())
    }

    pub(crate) fn new(collection: u64, path: ItemPath) -> Self {
        Self { collection, path }
    }
}

pub(crate) struct TreeRow<'a> {
    pub(crate) path: ItemPath,
    pub(crate) name: &'a str,
    pub(crate) kind: RowKind<'a>,
}

pub(crate) enum RowKind<'a> {
    Folder { open: bool },
    Request { method: &'a str },
}

/// The visible rows of the collection tree, top to bottom.
pub(crate) fn tree_rows<'a>(items: &'a [Item], open: &HashSet<ItemPath>) -> Vec<TreeRow<'a>> {
    fn visit<'a>(
        items: &'a [Item],
        parent: &[usize],
        open: &HashSet<ItemPath>,
        rows: &mut Vec<TreeRow<'a>>,
    ) {
        for (index, item) in items.iter().enumerate() {
            let mut path = parent.to_vec();
            path.push(index);
            let name = item.name();
            match item {
                Item::Folder(folder) => {
                    let is_open = open.contains(&path);
                    let kind = RowKind::Folder { open: is_open };
                    rows.push(TreeRow {
                        path: path.clone(),
                        name,
                        kind,
                    });
                    if is_open {
                        visit(&folder.item, &path, open, rows);
                    }
                }
                Item::Request(request) => rows.push(TreeRow {
                    path,
                    name,
                    kind: RowKind::Request {
                        method: request.request.method(),
                    },
                }),
            }
        }
    }
    let mut rows = Vec::new();
    visit(items, &[], open, &mut rows);
    rows
}

/// The requests that match a search, with the folders they are in.
pub(crate) fn matching_rows<'a>(items: &'a [Item], search: &str) -> Vec<TreeRow<'a>> {
    let search = search.to_lowercase();
    let everything = every_folder(items);
    let mut rows = tree_rows(items, &everything);
    // Folders come before what is in them, so go from the end.
    let mut kept: Vec<ItemPath> = Vec::new();
    rows.reverse();
    rows.retain(|row| {
        let keep = match row.kind {
            RowKind::Folder { .. } => kept.last().is_some_and(|path| path.starts_with(&row.path)),
            RowKind::Request { method } => {
                let address = match item_at(items, &row.path) {
                    Some(Item::Request(item)) => address(item),
                    _ => String::new(),
                };
                format!("{} {method} {address}", row.name)
                    .to_lowercase()
                    .contains(&search)
            }
        };
        if keep {
            kept.push(row.path.clone());
        }
        keep
    });
    rows.reverse();
    rows
}

fn every_folder(items: &[Item]) -> HashSet<ItemPath> {
    fn visit(items: &[Item], parent: &[usize], folders: &mut HashSet<ItemPath>) {
        for (index, item) in items.iter().enumerate() {
            if let Item::Folder(folder) = item {
                let path = [parent, &[index]].concat();
                visit(&folder.item, &path, folders);
                folders.insert(path);
            }
        }
    }
    let mut folders = HashSet::new();
    visit(items, &[], &mut folders);
    folders
}

/// A request's address with variables still in place.
pub(crate) fn address(item: &RequestItem) -> String {
    match &item.request {
        RequestSpec::Url(url) => url.clone(),
        RequestSpec::Full(request) => request.url.as_ref().map(Url::edit_text).unwrap_or_default(),
    }
}

/// The names of what an item is in, outermost first.
pub(crate) fn ancestors(collection: &Collection, path: &[usize]) -> Vec<String> {
    if path.is_empty() {
        return Vec::new();
    }
    let folders = (1..path.len()).filter_map(|depth| item_at(&collection.item, &path[..depth]));
    let folders = folders.map(|folder| folder.name().to_owned());
    [collection.name().to_owned()]
        .into_iter()
        .chain(folders)
        .collect()
}

pub(crate) fn item_at<'a>(items: &'a [Item], path: &[usize]) -> Option<&'a Item> {
    let (&index, rest) = path.split_first()?;
    let item = items.get(index)?;
    match item {
        _ if rest.is_empty() => Some(item),
        Item::Folder(folder) => item_at(&folder.item, rest),
        Item::Request(_) => None,
    }
}

pub(crate) fn item_at_mut<'a>(items: &'a mut [Item], path: &[usize]) -> Option<&'a mut Item> {
    let (&index, rest) = path.split_first()?;
    let item = items.get_mut(index)?;
    match item {
        _ if rest.is_empty() => Some(item),
        Item::Folder(folder) => item_at_mut(&mut folder.item, rest),
        Item::Request(_) => None,
    }
}

/// The list a path's last index counts in.
fn siblings<'a>(items: &'a mut Vec<Item>, path: &[usize]) -> Option<&'a mut Vec<Item>> {
    let (_, parent) = path.split_last()?;
    if parent.is_empty() {
        return Some(items);
    }
    match item_at_mut(items, parent)? {
        Item::Folder(folder) => Some(&mut folder.item),
        Item::Request(_) => None,
    }
}

/// Put an item at a path, shifting its later siblings. Returns false, changing
/// nothing, if there is no such place.
pub(crate) fn insert_item(items: &mut Vec<Item>, at: &[usize], item: Item) -> bool {
    match (siblings(items, at), at.last()) {
        (Some(list), Some(&index)) if index <= list.len() => {
            list.insert(index, item);
            true
        }
        _ => false,
    }
}

pub(crate) fn remove_item(items: &mut Vec<Item>, at: &[usize]) -> Option<Item> {
    let list = siblings(items, at)?;
    let index = *at.last()?;
    (index < list.len()).then(|| list.remove(index))
}

/// Where the item at `path` is after something was inserted at `at`.
pub(crate) fn path_after_insert(path: &[usize], at: &[usize]) -> ItemPath {
    let mut path = path.to_vec();
    let last = at.len() - 1;
    if path.len() > last && path[..last] == at[..last] && path[last] >= at[last] {
        path[last] += 1;
    }
    path
}

/// Where the item at `path` is after `at` was removed; None if it went too.
pub(crate) fn path_after_remove(path: &[usize], at: &[usize]) -> Option<ItemPath> {
    if path.starts_with(at) {
        return None;
    }
    let mut path = path.to_vec();
    let last = at.len() - 1;
    if path.len() > last && path[..last] == at[..last] && path[last] > at[last] {
        path[last] -= 1;
    }
    Some(path)
}

/// Move an item in front of whatever is at `to`. Returns its new path, or None
/// if nothing changed, such as when moving a folder into itself.
pub(crate) fn move_item(items: &mut Vec<Item>, from: &[usize], to: &[usize]) -> Option<ItemPath> {
    // In front of itself is where it already is; inside itself is nowhere.
    let target = path_after_remove(to, from)?;
    if target == from {
        return None;
    }
    let item = remove_item(items, from)?;
    if insert_item(items, &target, item.clone()) {
        return Some(target);
    }
    insert_item(items, from, item);
    None
}

/// Where the item at `path` is after [`move_item`].
pub(crate) fn path_after_move(path: &[usize], from: &[usize], target: &[usize]) -> ItemPath {
    match path_after_remove(path, from) {
        None => [target, &path[from.len()..]].concat(),
        Some(path) => path_after_insert(&path, target),
    }
}

/// What happened to a collection's tree.
pub(crate) enum Change<'a> {
    Insert(&'a [usize]),
    Remove(&'a [usize]),
    Move {
        from: &'a [usize],
        target: &'a [usize],
    },
}

impl Change<'_> {
    /// Where the item at `path` is now; None if it is gone.
    pub(crate) fn path(&self, path: &[usize]) -> Option<ItemPath> {
        match self {
            Self::Insert(at) => Some(path_after_insert(path, at)),
            Self::Remove(at) => path_after_remove(path, at),
            Self::Move { from, target } => Some(path_after_move(path, from, target)),
        }
    }

    /// Where something that was in front of the item at `path` belongs now. It
    /// stays when that item goes away.
    pub(crate) fn gap(&self, path: &[usize]) -> ItemPath {
        match self {
            Self::Move { from, target } if path == *from => path_after_insert(path, target),
            _ => self.path(path).unwrap_or_else(|| path.to_vec()),
        }
    }
}

/// Paths of all requests, in the order of [`Collection::requests`].
pub(crate) fn request_paths(items: &[Item]) -> Vec<ItemPath> {
    fn visit(items: &[Item], parent: &[usize], out: &mut Vec<ItemPath>) {
        for (index, item) in items.iter().enumerate() {
            let path = [parent, &[index]].concat();
            match item {
                Item::Folder(folder) => visit(&folder.item, &path, out),
                Item::Request(_) => out.push(path),
            }
        }
    }
    let mut out = Vec::new();
    visit(items, &[], &mut out);
    out
}

/// Name and auth of the closest parent that sets any.
pub(crate) fn inherited_auth<'a>(
    collection: &'a Collection,
    path: &[usize],
) -> Option<(&'a str, &'a Auth)> {
    (1..path.len())
        .rev()
        .find_map(|depth| match item_at(&collection.item, &path[..depth])? {
            Item::Folder(folder) => Some((folder.name.as_deref()?, folder.auth.as_ref()?)),
            Item::Request(_) => None,
        })
        .or_else(|| Some((collection.name(), collection.auth.as_ref()?)))
}

/// Where a dragged item lands, for a pointer at `height` (0 to 1) of a row.
pub(crate) fn drop_target(row: &TreeRow, height: f32) -> ItemPath {
    let mut before = row.path.clone();
    let mut after = row.path.clone();
    if let Some(index) = after.last_mut() {
        *index += 1;
    }
    match row.kind {
        RowKind::Folder { open, .. } if height > 0.25 && (open || height < 0.75) => {
            before.push(0);
            before
        }
        _ if height < 0.5 => before,
        _ => after,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items() -> Vec<Item> {
        serde_json::from_str(
            r#"[{"name": "Folder", "item": [{"name": "Inner", "request": "u"}]},
                {"name": "Last", "request": {"method": "POST"}}]"#,
        )
        .unwrap()
    }

    #[test]
    fn searching_keeps_the_folders_of_matches() {
        let items = items();
        let names = |search: &str| {
            let rows = matching_rows(&items, search);
            rows.iter().map(|row| row.name).collect::<Vec<_>>()
        };
        assert_eq!(names("INN"), ["Folder", "Inner"]);
        assert_eq!(names("post"), ["Last"]);
        assert!(names("nothing").is_empty());
        assert_eq!(names(""), ["Folder", "Inner", "Last"]);
    }

    #[test]
    fn only_open_folders_show_their_content() {
        let items = items();
        let names = |open: &HashSet<ItemPath>| {
            tree_rows(&items, open)
                .iter()
                .map(|row| row.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&HashSet::new()), ["Folder", "Last"]);
        assert_eq!(
            names(&HashSet::from([vec![0]])),
            ["Folder", "Inner", "Last"]
        );
    }

    #[test]
    fn paths_lead_back_to_their_items() {
        let items = items();
        for row in tree_rows(&items, &HashSet::from([vec![0]])) {
            assert_eq!(item_at(&items, &row.path).unwrap().name(), row.name);
        }
        assert!(item_at(&items, &[1, 0]).is_none());
    }

    /// Every item's path by name.
    fn paths(items: &[Item]) -> Vec<(String, ItemPath)> {
        fn visit(items: &[Item], parent: &[usize], out: &mut Vec<(String, ItemPath)>) {
            for (index, item) in items.iter().enumerate() {
                let path = [parent, &[index]].concat();
                out.push((item.name().to_owned(), path.clone()));
                if let Item::Folder(folder) = item {
                    visit(&folder.item, &path, out);
                }
            }
        }
        let mut out = Vec::new();
        visit(items, &[], &mut out);
        out
    }

    #[test]
    fn paths_follow_every_possible_move() {
        let original: Vec<Item> = serde_json::from_str(
            r#"[{"name": "a", "request": "u"},
                {"name": "b", "item": [{"name": "c", "request": "u"},
                    {"name": "d", "item": [{"name": "e", "request": "u"}]}, {"name": "f", "item": []}]},
                {"name": "g", "request": "u"}]"#,
        )
        .unwrap();
        let before = paths(&original);
        // Every item's place, and the end of every list.
        let mut targets: Vec<ItemPath> = before.iter().map(|(_, path)| path.clone()).collect();
        targets.extend([vec![3], vec![1, 3], vec![1, 1, 1], vec![1, 2, 0]]);
        let mut moves = 0;
        for (name, from) in &before {
            for to in &targets {
                let mut items = original.clone();
                let Some(target) = move_item(&mut items, from, to) else {
                    assert_eq!(items, original);
                    continue;
                };
                moves += 1;
                assert_eq!(item_at(&items, &target).unwrap().name(), name);
                assert_eq!(paths(&items).len(), before.len());
                for (name, path) in &before {
                    let path = path_after_move(path, from, &target);
                    assert_eq!(
                        item_at(&items, &path).unwrap().name(),
                        name,
                        "{from:?} {to:?}"
                    );
                }
            }
        }
        assert!(moves > 30);
    }

    #[test]
    fn auth_comes_from_the_closest_parent() {
        let collection: Collection = serde_json::from_str(
            r#"{"info": {"name": "C", "schema": "s"}, "auth": {"type": "basic"}, "item": [
                {"name": "F", "auth": {"type": "bearer"}, "item": [
                    {"name": "G", "item": [{"name": "r", "request": "u"}]}]},
                {"name": "s", "request": "u"}]}"#,
        )
        .unwrap();
        let from = |path: &[usize]| inherited_auth(&collection, path).unwrap().0;
        assert_eq!(from(&[0, 0, 0]), "F");
        assert_eq!(from(&[0]), "C");
        assert_eq!(from(&[1]), "C");
    }

    #[test]
    fn request_paths_match_the_run_order() {
        let mut collection = Collection::new("c");
        collection.item = items();
        let paths = request_paths(&collection.item);
        assert_eq!(paths, [vec![0, 0], vec![1]]);
        for (path, request) in paths.iter().zip(collection.requests()) {
            assert_eq!(
                item_at(&collection.item, path).unwrap().name(),
                request.name.as_deref().unwrap()
            );
        }
    }
}
