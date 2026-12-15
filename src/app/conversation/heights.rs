use super::*;

// Fenwick tree over message heights, including trailing row spacing. Store
// prefix sums in f64 so thousands of fractional heights don't move the cursor.
#[derive(Default)]
pub(in crate::app) struct Heights {
    pub(super) writing: Option<u64>,
    pub(super) read_only: bool,
    width: f32,
    spacing: f32,
    pinned: Option<(usize, f32)>,
    key: Option<Id>,
    viewport: Option<(usize, f32, bool)>,
    // Only repeated activities need an index. Hidden rows keep their original
    // search offsets but contribute neither height nor spacing.
    groups: std::collections::BTreeMap<usize, usize>,
    sizes: Vec<f32>,
    tree: Vec<f64>,
}

fn lowbit(n: usize) -> usize {
    n.isolate_lowest_one()
}

impl Heights {
    pub(super) fn set_key(&mut self, key: Id) {
        if self.key != Some(key) {
            self.key = Some(key);
            self.viewport = None;
            self.pinned = None;
            self.groups.clear();
            self.sizes.clear();
            self.tree.clear();
        }
    }
    // Rebuild group boundaries across the join, then keep the old start row
    // at the same pixel. Prefix sums use the same estimates as transcript().
    pub(super) fn restore_page(
        &mut self,
        entries: &[Entry],
        inserted: usize,
        more: bool,
    ) -> Option<f32> {
        let (old, offset, button) = self.viewport?;
        let added = inserted.saturating_sub(old);
        if added == 0 || added > entries.len() {
            return None;
        }
        self.pinned = None;
        self.groups.clear();
        self.sizes.clear();
        self.tree.clear();
        self.sync(entries, self.width, self.spacing);
        let delta = if button && !more {
            32. + self.spacing
        } else {
            0.
        };
        Some((offset + self.before(added) - delta).max(0.))
    }

    pub(super) fn track_viewport(&mut self, inserted: usize, offset: f32, more: bool) -> bool {
        let old = self.viewport.replace((inserted, offset, more));
        more && offset < 220. && old.is_some_and(|(n, y, _)| n == inserted && offset + 0.1 < y)
    }

    pub(super) fn sync(&mut self, entries: &[Entry], width: f32, spacing: f32) {
        // Preserve offscreen measurements and group boundaries across a resize.
        // Visible rows are always remeasured by transcript(). Resetting every
        // height to a guess here makes the scroll anchor jump with every pixel.
        self.width = width;
        if self.spacing != spacing || self.sizes.len() > entries.len() {
            self.pinned = None;
            self.groups.clear();
            self.sizes.clear();
            self.tree.clear();
            self.spacing = spacing;
        }
        let start = self.sizes.len();
        if start == entries.len() {
            return;
        }
        let initial = |entry: &Entry| -> f32 {
            entry
                .size
                .filter(|(prior, _)| (*prior - width).abs() < 0.5)
                .map(|(_, h)| h)
                .unwrap_or(if !entry.label.is_empty() {
                    28.0
                } else if entry.user {
                    58.0
                } else {
                    86.0
                })
                + spacing
        };
        self.sizes.reserve(entries.len() - start);
        for i in start..entries.len() {
            let entry = &entries[i];
            let joined = i > 0
                && entry.activity.is_some()
                && entry.activity == entries[i - 1].activity
                && entry.turn_id == entries[i - 1].turn_id;
            if joined {
                let head = self.head(i - 1);
                self.groups.insert(head, i + 1);
                if !entries[head].expanded {
                    self.sizes.push(0.);
                    continue;
                }
            }
            self.sizes.push(initial(entry));
        }
        if start == 0 {
            self.tree.resize(entries.len() + 1, 0.0);
            for (idx, h) in self.sizes.iter().enumerate() {
                let i = idx + 1;
                self.tree[i] += f64::from(*h);
                let parent = i + lowbit(i);
                if parent < self.tree.len() {
                    self.tree[parent] += self.tree[i];
                }
            }
        } else {
            for i in start + 1..=entries.len() {
                let previous = self.sum(i - 1) - self.sum(i - lowbit(i));
                self.tree.push(previous + f64::from(self.sizes[i - 1]));
            }
        }
    }

    // Keep the source row and its search offsets. Only its display moves to
    // the live reply panel, and the previous height returns after a choice.
    pub(super) fn pin(&mut self, index: Option<usize>) {
        if self.pinned.map(|(i, _)| i) == index {
            return;
        }
        if let Some((i, h)) = self.pinned.take()
            && i < self.sizes.len()
        {
            self.measure(i, h);
        }
        if let Some(i) = index.filter(|i| *i < self.sizes.len()) {
            self.pinned = Some((i, self.height(i)));
            self.measure(i, -self.spacing);
        }
    }

    pub(super) fn head(&self, i: usize) -> usize {
        self.groups
            .range(..=i)
            .next_back()
            .filter(|(_, end)| i < **end)
            .map_or(i, |(&head, _)| head)
    }
    pub(super) fn group_end(&self, i: usize) -> Option<usize> {
        self.groups.get(&i).copied()
    }
    pub(super) fn toggle(&mut self, rows: &mut [Entry], head: usize) {
        let open = !rows[head].expanded;
        rows[head].expanded = open;
        let end = self.groups[&head];
        for (i, row) in rows.iter().enumerate().take(end).skip(head + 1) {
            let h = row
                .size
                .filter(|(w, _)| (*w - self.width).abs() < 0.5)
                .map_or(28., |(_, h)| h);
            self.measure(i, if open { h } else { -self.spacing });
        }
    }
    fn sum(&self, mut end: usize) -> f64 {
        let mut total = 0.0;
        while end > 0 {
            total += self.tree[end];
            end -= lowbit(end);
        }
        total
    }
    pub(super) fn before(&self, end: usize) -> f32 {
        self.sum(end) as f32
    }
    pub(super) fn height(&self, index: usize) -> f32 {
        self.sizes[index] - self.spacing
    }
    pub(super) fn measure(&mut self, index: usize, height: f32) {
        let size = height + self.spacing;
        let delta = f64::from(size) - f64::from(self.sizes[index]);
        if delta == 0.0 {
            return;
        }
        self.sizes[index] = size;
        let mut i = index + 1;
        while i < self.tree.len() {
            self.tree[i] += delta;
            i += lowbit(i);
        }
    }
    pub(super) fn first_visible(&self, offset: f32) -> usize {
        if offset <= 0.0 || self.sizes.is_empty() {
            return 0;
        }
        let mut step = self.sizes.len().next_power_of_two();
        let mut i = 0;
        let mut remaining = f64::from(offset);
        while step > 0 {
            let next = i + step;
            if next < self.tree.len() && self.tree[next] <= remaining {
                remaining -= self.tree[next];
                i = next;
            }
            step >>= 1;
        }
        i
    }
}

#[test]
fn variable_heights_support_resize_append_and_exact_boundaries() {
    let mut rows = Heights::default();
    let mut entries: Vec<_> = (0..400)
        .map(|i| Entry {
            user: i % 2 == 0,
            ..Default::default()
        })
        .collect();
    for len in [1, 2, 3, 17, 256, 377, 400] {
        rows.sync(&entries[..len], 600.0, 6.0);
        for i in 0..len {
            let value = (i % 31) as f32 + 10.25;
            rows.measure(i, value);
            assert_eq!(rows.first_visible(rows.before(i)), i);
            assert_eq!(rows.first_visible(rows.before(i + 1) - 0.25), i);
        }
        assert_eq!(rows.first_visible(rows.before(len)), len);
    }
    entries[0].size = Some((350.0, 101.0));
    rows.sync(&entries, 350.0, 6.0);
    assert_eq!(rows.before(1), 16.25);
    rows.measure(0, 101.);
    let anchor = rows.before(320);
    for width in 350..820 {
        rows.sync(&entries, width as f32, 6.);
        assert_eq!(rows.before(320), anchor);
    }
    assert_eq!(rows.before(1), 107.);
    rows.sync(&[], 350.0, 6.0);
    assert_eq!(rows.before(0), 0.0);
}

#[test]
fn activities_fold_incrementally_and_preserve_source_indices() {
    use crate::chat::Activity::*;
    let mut rows = Heights::default();
    let mut items = [
        Some(Command),
        Some(Command),
        Some(Command),
        Some(Command),
        None,
        Some(Tool),
        Some(Tool),
        Some(Search),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, a)| Entry {
        activity: a,
        turn_id: if i < 3 { "one" } else { "two" }.into(),
        label: "tool".into(),
        ..Default::default()
    })
    .collect::<Vec<_>>();
    for n in 1..=items.len() {
        rows.sync(&items[..n], 600., 6.);
    }
    assert_eq!(rows.group_end(0), Some(3));
    assert_eq!(rows.first_visible(34.), 3);
    assert_eq!(rows.head(2), 0);
    assert_eq!(rows.head(3), 3);
    assert_eq!(rows.head(6), 5);
    assert_eq!(rows.head(7), 7);
    assert_eq!(rows.before(8), 170.);
    rows.toggle(&mut items, 0);
    assert_eq!(rows.before(8), 238.);
    rows.sync(&items, 400., 6.);
    assert_eq!(rows.first_visible(34.), 1);
    rows.toggle(&mut items, 0);
    assert_eq!(rows.first_visible(34.), 3);
    assert_eq!(rows.before(8), 170.);
}
