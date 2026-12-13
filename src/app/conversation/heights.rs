use super::*;

// Fenwick tree over message heights, including trailing row spacing. Store
// prefix sums in f64 so thousands of fractional heights don't move the cursor.
#[derive(Default)]
pub(in crate::app) struct Heights {
    width: f32,
    spacing: f32,
    key: Option<Id>,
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
            self.sizes.clear();
            self.tree.clear();
        }
    }
    pub(super) fn sync(&mut self, entries: &[Entry], width: f32, spacing: f32) {
        if (self.width - width).abs() >= 0.5
            || self.spacing != spacing
            || self.sizes.len() > entries.len()
        {
            self.sizes.clear();
            self.tree.clear();
            self.width = width;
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
        self.sizes.extend(entries[start..].iter().map(initial));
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
    assert_eq!(rows.before(1), 107.0);
    rows.sync(&[], 350.0, 6.0);
    assert_eq!(rows.before(0), 0.0);
}
