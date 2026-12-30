//! A page belongs to one view or one queue order. Its owner checks the
//! generation before completing a read. Rendering can ask for a row repeatedly.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageSlot {
    Rows(usize),
    Extend,
}

pub enum ReadKey {
    Library(u64, usize),
    Queue(Arc<[u64]>, PageSlot),
}

enum Read {
    Pending,
    Failed(Instant),
}

#[derive(Default)]
pub(super) struct PageCache<const LIMIT: usize> {
    rows: HashMap<usize, Vec<Item>>,
    reads: RefCell<HashMap<PageSlot, Read>>,
}

impl<const LIMIT: usize> PageCache<LIMIT> {
    pub fn get(&self, start: usize) -> Option<&[Item]> {
        self.rows.get(&start).map(Vec::as_slice)
    }

    pub fn loaded_len(&self) -> usize {
        self.rows.values().map(Vec::len).sum()
    }

    pub fn take_first(&mut self) -> Option<Vec<Item>> {
        self.rows.remove(&0)
    }

    pub fn begin(&self, slot: PageSlot) -> bool {
        let mut reads = self.reads.borrow_mut();
        match reads.get(&slot) {
            Some(Read::Pending) => return false,
            // A persistent I/O failure must not cause a request every frame.
            Some(Read::Failed(until)) if Instant::now() < *until => return false,
            _ => (),
        }
        reads.insert(slot, Read::Pending);
        true
    }

    pub fn pending(&self, start: usize) -> bool {
        matches!(
            self.reads.borrow().get(&PageSlot::Rows(start)),
            Some(Read::Pending)
        )
    }

    pub fn failed(&self, start: usize) -> bool {
        matches!(
            self.reads.borrow().get(&PageSlot::Rows(start)),
            Some(Read::Failed(_))
        )
    }

    pub fn fail(&mut self, slot: PageSlot) -> bool {
        let now = Instant::now();
        let reads = self.reads.get_mut();
        reads.retain(|key, state| {
            *key == PageSlot::Rows(0) || !matches!(state, Read::Failed(until) if *until <= now)
        });
        let Some(read @ Read::Pending) = reads.get_mut(&slot) else {
            return false;
        };
        *read = Read::Failed(now + Duration::from_secs(2));
        true
    }

    pub fn insert(&mut self, start: usize, rows: Vec<Item>) {
        self.reads.get_mut().remove(&PageSlot::Rows(start));
        self.rows.insert(start, rows);
        if self.rows.len() > LIMIT
            && let Some(&far) = self.rows.keys().max_by_key(|i| i.abs_diff(start))
        {
            self.rows.remove(&far);
        }
    }

    pub fn clear(&mut self) {
        self.rows.clear();
        self.reads.get_mut().clear();
    }

    pub fn appended(&mut self) {
        self.rows.retain(|_, rows| rows.len() == PAGE);
        self.reads.get_mut().clear();
    }

    /// The worker successfully read the queue again. Permit fresh attempts
    /// immediately but don't duplicate reads that are still in flight.
    pub fn refreshed(&mut self, tail: QueueTail) {
        // An empty extension can finish without changing a single visible
        // key. A later playlist edit may then add an entirely new tail.
        self.reads.get_mut().retain(|slot, state| {
            matches!(state, Read::Pending) && (*slot != PageSlot::Extend || tail.count > 0)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_keeps_nearby_pages_and_append_keeps_only_complete_pages() {
        let mut pages = PageCache::<2>::default();
        for start in [0, PAGE * 4, PAGE] {
            pages.insert(start, vec![Item::default(); PAGE]);
        }
        assert!(pages.get(0).is_some() && pages.get(PAGE).is_some());
        assert!(pages.get(PAGE * 4).is_none());
        pages.insert(PAGE, vec![Item::default()]);
        assert!(pages.begin(PageSlot::Extend));
        pages.appended();
        assert!(pages.get(0).is_some() && pages.get(PAGE).is_none());
        assert!(pages.begin(PageSlot::Extend));
    }

    #[test]
    fn failed_reads_wait_before_retrying_on_demand() {
        let mut pages = PageCache::<2>::default();
        let slot = PageSlot::Rows(PAGE);
        assert!(pages.begin(slot));
        assert!(pages.fail(slot));
        assert!(!pages.begin(slot));
        pages
            .reads
            .get_mut()
            .insert(slot, Read::Failed(Instant::now()));
        assert!(pages.begin(slot));
        assert!(!pages.begin(slot));
        pages.insert(PAGE, vec![]);
        assert!(!pages.fail(slot));
    }
}
