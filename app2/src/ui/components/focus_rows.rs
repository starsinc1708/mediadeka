use std::{collections::HashMap, hash::Hash, rc::Rc};

use gpui::{App, FocusHandle, ListState, Pixels};

pub(in crate::ui) struct FocusRows<K> {
    keys: Vec<K>,
    handles: Rc<HashMap<K, FocusHandle>>,
}

impl<K> Default for FocusRows<K> {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            handles: Rc::default(),
        }
    }
}

impl<K: Clone + Eq + Hash> FocusRows<K> {
    pub(in crate::ui) fn sync(
        &mut self,
        list: &ListState,
        keys: Vec<K>,
        prefix: usize,
        empty: usize,
        height: Pixels,
        cx: &App,
    ) {
        let start = self
            .keys
            .iter()
            .zip(&keys)
            .take_while(|(a, b)| a == b)
            .count();
        let count = prefix + keys.len() + usize::from(keys.is_empty()) * empty;
        if start == keys.len() && start == self.keys.len() && count == list.item_count() {
            return;
        }
        let mut anchor = list.logical_scroll_top();
        if let Some(key) = anchor
            .item_ix
            .checked_sub(prefix)
            .and_then(|i| self.keys.get(i))
        {
            anchor.item_ix = keys.iter().position(|k| k == key).map_or_else(
                || anchor.item_ix.min(count.saturating_sub(1)),
                |i| prefix + i,
            );
        }
        let handles = Rc::make_mut(&mut self.handles);
        let retained = keys[start..]
            .iter()
            .map(|key| {
                let focus = handles
                    .remove(key)
                    .unwrap_or_else(|| cx.focus_handle().tab_stop(true));
                (key.clone(), focus)
            })
            .collect::<Vec<_>>();
        for key in &self.keys[start..] {
            handles.remove(key);
        }
        handles.extend(retained);
        let from = (prefix + start).min(list.item_count());
        list.splice_focusable(
            from..list.item_count(),
            (from..count).map(|i| {
                i.checked_sub(prefix)
                    .and_then(|i| keys.get(i))
                    .and_then(|key| handles.get(key))
                    .cloned()
            }),
        );
        list.clone().with_uniform_item_height(height);
        list.scroll_to(anchor);
        self.keys = keys;
    }

    pub(in crate::ui) fn get(&self, index: usize) -> Option<&FocusHandle> {
        self.handles.get(self.keys.get(index)?)
    }

    pub(in crate::ui) fn handles(&self) -> Rc<HashMap<K, FocusHandle>> {
        self.handles.clone()
    }
}

#[cfg(all(test, feature = "capture"))]
mod tests {
    use super::*;
    use gpui::{ListAlignment, ListOffset, TestAppContext, px};

    #[gpui::test]
    fn appended_and_reordered_rows_keep_their_anchor_and_focus(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let list = ListState::new(2, ListAlignment::Top, px(100.));
            let mut rows = FocusRows::default();
            rows.sync(&list, vec![7, 9], 2, 1, px(54.), cx);
            let focus = rows.get(1).unwrap().clone();
            list.scroll_to(ListOffset {
                item_ix: 3,
                offset_in_item: px(17.),
            });
            rows.sync(&list, vec![7, 9, 12], 2, 1, px(54.), cx);
            assert_eq!(list.logical_scroll_top().item_ix, 3);
            assert_eq!(list.logical_scroll_top().offset_in_item, px(17.));
            rows.sync(&list, vec![9, 12, 7], 2, 1, px(54.), cx);
            assert_eq!(rows.get(0), Some(&focus));
            assert_eq!(list.logical_scroll_top().item_ix, 2);
            assert_eq!(list.logical_scroll_top().offset_in_item, px(17.));
            rows.sync(&list, Vec::new(), 2, 1, px(54.), cx);
            assert_eq!(list.item_count(), 3);
        });
    }
}
