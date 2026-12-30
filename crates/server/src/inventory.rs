//! Things that hold items: backpacks, banks, what is worn, and the shelves of shops.

use crate::types::Types;
use std::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Item {
    pub obj: i32,
    pub count: i32,
}

#[derive(Clone, Debug)]
pub struct Inventory {
    pub kind: i32,
    /// Everything goes on one pile, as in a bank.
    stackall: bool,
    slots: Vec<Option<Item>>,
    /// What clients that look at it have not seen yet.
    pub changed: BTreeSet<usize>,
}

impl Inventory {
    pub fn new(types: &Types, kind: i32) -> Self {
        let t = types.invs.at(kind);
        let mut inv = Inventory { kind, stackall: t.stackall, slots: vec![None; t.size as usize], changed: BTreeSet::new() };
        for (slot, stock) in t.stock.iter().enumerate() {
            inv.set(slot, Some(Item { obj: stock.obj, count: stock.count }));
        }
        inv
    }

    pub fn size(&self) -> usize {
        self.slots.len()
    }
    pub fn get(&self, slot: usize) -> Option<Item> {
        self.slots.get(slot).copied().flatten()
    }
    pub fn set(&mut self, slot: usize, item: Option<Item>) {
        if let Some(at) = self.slots.get_mut(slot) {
            *at = item;
            self.changed.insert(slot);
        }
    }
    pub fn slots(&self) -> &[Option<Item>] {
        &self.slots
    }
    pub fn items(&self) -> impl Iterator<Item = Item> {
        self.slots.iter().flatten().copied()
    }
    pub fn has_at(&self, slot: i32, obj: i32) -> bool {
        usize::try_from(slot).is_ok_and(|s| self.get(s).is_some_and(|i| i.obj == obj))
    }
    pub fn free(&self) -> i32 {
        self.slots.iter().filter(|s| s.is_none()).count() as i32
    }
    pub fn total(&self, obj: i32) -> i32 {
        self.items().filter(|i| i.obj == obj).fold(0, |sum: i32, i| sum.saturating_add(i.count))
    }
    /// Whether these go on one pile here.
    pub fn stacks(&self, types: &Types, obj: i32) -> bool {
        self.stackall || types.objs.at(obj).stackable
    }
    pub fn clear(&mut self) {
        for slot in 0..self.slots.len() {
            if self.slots[slot].is_some() {
                self.set(slot, None);
            }
        }
    }

    /// Puts in as many as fit and says how many that were.
    pub fn add(&mut self, types: &Types, obj: i32, count: i32) -> i32 {
        if self.stacks(types, obj) {
            let pile = self.slots.iter().position(|s| s.is_some_and(|i| i.obj == obj));
            let Some(slot) = pile.or_else(|| self.slots.iter().position(Option::is_none)) else { return 0 };
            let before = self.get(slot).map_or(0, |i| i.count);
            let after = before.saturating_add(count);
            self.set(slot, Some(Item { obj, count: after }));
            return after - before;
        }
        let mut added = 0;
        for slot in 0..self.slots.len() {
            if self.slots[slot].is_none() {
                self.set(slot, Some(Item { obj, count: 1 }));
                added += 1;
                // Checked after the first one, so that asking for none gives one, as it always has.
                if added >= count {
                    break;
                }
            }
        }
        added
    }

    /// Takes out as many as there are, from `begin` on and then from before it.
    pub fn remove(&mut self, types: &Types, obj: i32, count: i32, begin: usize) -> i32 {
        // Shops keep an empty place for what they usually sell.
        let keep = types.invs.at(self.kind).stock.iter().any(|s| s.obj == obj);
        let mut removed = 0;
        for slot in (begin..self.slots.len()).chain(0..begin.min(self.slots.len())) {
            let Some(item) = self.slots[slot].filter(|i| i.obj == obj) else { continue };
            let taken = item.count.min(count - removed);
            removed += taken;
            let left = item.count - taken;
            self.set(slot, (left != 0 || keep).then_some(Item { obj, count: left }));
            if removed >= count {
                break;
            }
        }
        removed
    }
}
