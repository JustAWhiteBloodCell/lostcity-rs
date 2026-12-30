//! Lists that are walked while what is on them runs, and may change them.
//!
//! The original decides on the next item before it handles one. So what is added while the last item is
//! handled has to wait for the next tick, and an item that is taken off right before its turn still gets it.

pub struct Queue<T> {
    items: Vec<(u64, T)>,
    serial: u64,
    next: Option<u64>,
    /// What was up next when it was taken off.
    ghost: Option<(u64, T)>,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Queue { items: Vec::new(), serial: 0, next: None, ghost: None }
    }
}

impl<T> Queue<T> {
    pub fn push(&mut self, item: T) {
        self.serial += 1;
        self.items.push((self.serial, item));
    }
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.items.iter().map(|i| &i.1)
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn retain(&mut self, keep: impl Fn(&T) -> bool) {
        let mut at = 0;
        while at < self.items.len() {
            if keep(&self.items[at].1) {
                at += 1;
                continue;
            }
            let gone = self.items.remove(at);
            if Some(gone.0) == self.next {
                self.ghost = Some(gone);
            }
        }
    }
    pub fn clear(&mut self) {
        self.retain(|_| false);
    }

    fn id_at(&self, at: usize) -> Option<u64> {
        self.items.get(at).map(|i| i.0)
    }
    /// Starts at the front.
    pub fn first(&mut self) -> Option<u64> {
        self.ghost = None;
        self.next = self.id_at(1);
        self.id_at(0)
    }
    pub fn following(&mut self) -> Option<u64> {
        let id = self.next.take()?;
        self.next = self.items.iter().position(|i| i.0 == id).and_then(|at| self.id_at(at + 1));
        Some(id)
    }
    pub fn get(&mut self, id: u64) -> Option<&mut T> {
        self.items.iter_mut().chain(&mut self.ghost).find(|i| i.0 == id).map(|i| &mut i.1)
    }
    pub fn take(&mut self, id: u64) -> Option<T> {
        match self.items.iter().position(|i| i.0 == id) {
            Some(at) => Some(self.items.remove(at).1),
            None => self.ghost.take_if(|g| g.0 == id).map(|g| g.1),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(q: &mut Queue<i32>, mut act: impl FnMut(&mut Queue<i32>, i32)) -> Vec<i32> {
        let mut seen = Vec::new();
        let mut at = q.first();
        while let Some(id) = at {
            let v = q.take(id).unwrap();
            seen.push(v);
            act(q, v);
            at = q.following();
        }
        seen
    }

    #[test]
    fn changes_on_the_way() {
        let mut q = Queue::default();
        [1, 2, 3].into_iter().for_each(|v| q.push(v));
        // Added before the last one, so it is reached.
        assert_eq!(walk(&mut q, |q, v| if v == 2 { q.push(4) }), [1, 2, 3, 4]);
        [1, 2].into_iter().for_each(|v| q.push(v));
        assert_eq!(walk(&mut q, |q, v| if v == 2 { q.push(5) }), [1, 2]);
        assert_eq!(walk(&mut q, |_, _| {}), [5]);
        [1, 2, 3].into_iter().for_each(|v| q.push(v));
        assert_eq!(walk(&mut q, |q, v| if v == 1 { q.clear() }), [1, 2]);
        assert!(q.is_empty());
    }
}
