//! View state rules, with no egui and no I/O.
use restman_collection::Item;
use std::collections::HashSet;

/// Position of an item: its index at each level of folders.
pub(crate) type ItemPath = Vec<usize>;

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

pub(crate) fn item_at<'a>(items: &'a [Item], path: &[usize]) -> Option<&'a Item> {
    let (&index, rest) = path.split_first()?;
    let item = items.get(index)?;
    match item {
        _ if rest.is_empty() => Some(item),
        Item::Folder(folder) => item_at(&folder.item, rest),
        Item::Request(_) => None,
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
}
