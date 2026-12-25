//! Deleted items, for as long as the message about them offers to undo it.
use super::*;

pub(crate) struct Deleted {
    pub(crate) id: u64,
    /// Where the item goes back to. Follows changes to the tree.
    place: Place,
    item: Item,
    // The paths in what follows start from the item.
    /// Its tabs with their positions, and whether they were active.
    tabs: Vec<(usize, bool, Tab)>,
    open_folders: Vec<ItemPath>,
    /// What the runner left out of it, and what it was set up to run.
    skipped: Vec<ItemPath>,
    scope: Option<ItemPath>,
    /// Items that had been deleted from this folder before.
    within: Vec<Deleted>,
}

/// The rest of a path to something in, or to, the item at `root`.
fn below(path: &[usize], root: &[usize]) -> Option<ItemPath> {
    path.strip_prefix(root).map(<[usize]>::to_vec)
}

impl Deleted {
    pub(super) fn is_in(&self, collection: u64) -> bool {
        self.place.collection == collection
    }
}

impl RestmanApp {
    pub(super) fn delete(&mut self, place: Place) {
        let Place { collection, path } = &place;
        let Some(open) = self.collection_mut(*collection) else {
            return;
        };
        let Some(item) = remove_item(&mut open.file.document.content.item, path) else {
            return;
        };
        open.file.dirty = true;
        let open_folders = open.open_folders.iter();
        let open_folders = open_folders.filter_map(|other| below(other, path));
        let open_folders = open_folders.collect();

        let mut tabs = Vec::new();
        let active = self.tab().map(|tab| tab.id);
        for index in (0..self.tabs.len()).rev() {
            let Subject::Item(other) = &self.tabs[index].subject else {
                continue;
            };
            let rest = below(&other.path, path).filter(|_| other.collection == *collection);
            if let Some(rest) = rest
                && let Some(mut tab) = self.take_tab(index)
            {
                // Nothing goes on being sent for a deleted request.
                tab.pending = None;
                tab.subject = Subject::Item(Place::new(*collection, rest));
                tabs.push((index, active == Some(tab.id), tab));
            }
        }
        tabs.reverse();

        let runs = self.runner.scope.collection == *collection;
        let skipped = self.runner.skipped.iter().filter(|_| runs);
        let skipped = skipped.filter_map(|other| below(other, path)).collect();
        let scope = below(&self.runner.scope.path, path).filter(|_| runs);

        let mut within = Vec::new();
        for mut other in std::mem::take(&mut self.deleted) {
            if other.place != place
                && other.place.collection == *collection
                && let Some(rest) = below(&other.place.path, path)
            {
                other.place.path = rest;
                within.push(other);
                continue;
            }
            self.deleted.push(other);
        }
        // After what was in front of it, before what follows it.
        let index = self.deleted.partition_point(|other| other.place <= place);
        self.remap(*collection, &Change::Remove(path));

        let id = self.new_id();
        self.toasts.push(Toast {
            text: format!("Deleted \u{201c}{}\u{201d}", shortened(item.name(), 40)),
            undo: Some(id),
            ..Toast::default()
        });
        let deleted = Deleted {
            id,
            place,
            item,
            tabs,
            open_folders,
            skipped,
            scope,
            within,
        };
        self.deleted.insert(index, deleted);
    }

    /// Put a deleted item back with everything that belonged to it.
    pub(super) fn undo_delete(&mut self, id: u64) {
        let Some(index) = self.deleted.iter().position(|deleted| deleted.id == id) else {
            return;
        };
        let deleted = self.deleted.remove(index);
        let places: Vec<_> = self
            .deleted
            .iter()
            .map(|other| other.place.clone())
            .collect();
        self.toasts.retain(|toast| toast.undo != Some(id));
        let place = deleted.place;
        let path = &place.path;
        let name = shortened(deleted.item.name(), 40);
        let Some(open) = self.collection_mut(place.collection) else {
            return;
        };
        if !insert_item(&mut open.content_mut().item, path, deleted.item) {
            self.error = Some(format!("\u{201c}{name}\u{201d} could not be put back."));
            return;
        }
        self.remap(place.collection, &Change::Insert(path));
        // What goes in front of the item stays there.
        for (other, was) in self.deleted.iter_mut().zip(places).take(index) {
            if was == place {
                other.place = was;
            }
        }

        let full = |rest: &[usize]| [path, rest].concat();
        if let Some(open) = self.collection_mut(place.collection) {
            open.collapsed = false;
            let parents = (1..path.len()).map(|depth| path[..depth].to_vec());
            open.open_folders.extend(parents);
            let folders = deleted.open_folders.iter();
            open.open_folders.extend(folders.map(|rest| full(rest)));
        }
        if self.runner.scope.collection == place.collection {
            let skipped = deleted.skipped.iter().map(|rest| full(rest));
            self.runner.skipped.extend(skipped);
            // Unless it has been set up for something else since.
            if let Some(rest) = deleted.scope
                && self.runner.scope.path.is_empty()
            {
                self.runner.scope.path = full(&rest);
            }
        }
        for (index, active, mut tab) in deleted.tabs {
            if let Subject::Item(place) = &mut tab.subject {
                place.path = full(&place.path);
            }
            tab.preview &= !self.tabs.iter().any(|tab| tab.preview);
            let index = index.min(self.tabs.len());
            self.tabs.insert(index, tab);
            if active {
                self.active = index;
            } else if self.active >= index && self.tabs.len() > 1 {
                self.active += 1;
            }
        }
        for mut other in deleted.within {
            other.place.path = full(&other.place.path);
            self.deleted.push(other);
        }
        self.sort_deleted();
        self.toast(format!("Restored \u{201c}{name}\u{201d}"));
    }

    /// Forget what no message offers to undo any more.
    pub(super) fn forget_deleted(&mut self) {
        let toasts = &self.toasts;
        self.deleted
            .retain(|deleted| toasts.iter().any(|toast| toast.undo == Some(deleted.id)));
    }

    /// Follow a change to a collection's tree.
    pub(super) fn follow(&mut self, collection: u64, change: &Change) {
        for deleted in &mut self.deleted {
            if deleted.place.collection == collection {
                deleted.place.path = change.gap(&deleted.place.path);
            }
        }
        self.sort_deleted();
    }

    /// In the order of the tree. Items that go to the same place keep theirs.
    fn sort_deleted(&mut self) {
        self.deleted.sort_by(|a, b| a.place.cmp(&b.place));
    }
}
