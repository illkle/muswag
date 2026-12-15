use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Occurrence {
    pub key: u64,
    pub id: String,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Queue {
    serial: u64,
    pub current: Option<Occurrence>,
    pub manual: VecDeque<Occurrence>,
    source: Vec<Occurrence>,
    order: Vec<usize>,
    cursor: usize,
    history: Vec<Occurrence>,
    pub shuffled: bool,
}
impl Queue {
    fn occurrence(&mut self, id: String) -> Occurrence {
        self.serial += 1;
        Occurrence {
            key: self.serial,
            id,
        }
    }
    pub fn enqueue(&mut self, ids: Vec<String>) {
        for id in ids {
            let item = self.occurrence(id);
            self.manual.push_back(item);
        }
    }
    pub fn remove(&mut self, key: u64) {
        self.manual.retain(|i| i.key != key)
    }
    pub fn move_before(&mut self, key: u64, before: u64) {
        if key == before || !self.manual.iter().any(|i| i.key == before) {
            return;
        }
        if let Some(at) = self.manual.iter().position(|i| i.key == key) {
            let item = self.manual.remove(at).unwrap();
            let index = self.manual.iter().position(|i| i.key == before).unwrap();
            self.manual.insert(index, item);
        }
    }
    pub fn upcoming(&self) -> impl Iterator<Item = &Occurrence> {
        self.order
            .iter()
            .skip(self.cursor)
            .map(|&i| &self.source[i])
    }
    pub fn start(&mut self, ids: Vec<String>, at: Option<usize>) {
        self.history.clear();
        self.source = ids.into_iter().map(|id| self.occurrence(id)).collect();
        self.order = (0..self.source.len()).collect();
        self.cursor = at.unwrap_or(0);
        if at.is_none() || self.shuffled {
            self.shuffled = true;
            self.order.shuffle(&mut rand::rng());
            if let Some(index) = at
                && let Some(i) = self.order.iter().position(|&x| x == index)
            {
                self.order.swap(i, 0)
            }
            self.cursor = 0;
        }
        let current = self.upcoming().next().cloned();
        self.current = current;
        if self.current.is_some() {
            self.cursor += 1;
        }
    }
    pub fn shuffle(&mut self, enabled: bool) {
        if enabled == self.shuffled {
            return;
        }
        self.shuffled = enabled;
        if enabled {
            self.order[self.cursor..].shuffle(&mut rand::rng());
        } else {
            self.cursor = self.cursor.checked_sub(1).map_or(0, |n| self.order[n] + 1);
            self.order = (0..self.source.len()).collect();
        }
    }
    pub fn advance(&mut self) {
        if let Some(old) = self.current.take() {
            self.history.push(old)
        }
        self.current = self.manual.pop_front().or_else(|| {
            let next = self.upcoming().next().cloned();
            if next.is_some() {
                self.cursor += 1;
            }
            next
        });
    }
    pub fn previous(&mut self) {
        if let Some(previous) = self.history.pop() {
            if let Some(old) = self.current.take() {
                self.manual.push_front(old)
            }
            self.current = Some(previous)
        } else if self.cursor > 1 {
            self.cursor -= 1;
            self.current = Some(self.source[self.order[self.cursor - 1]].clone());
        }
    }
    pub fn select(&mut self, key: u64) {
        if let Some(i) = self.manual.iter().position(|i| i.key == key) {
            if let Some(old) = self.current.take() {
                self.history.push(old)
            }
            self.current = self.manual.remove(i);
        } else if let Some(i) = self.order.iter().position(|&i| self.source[i].key == key) {
            if let Some(old) = self.current.take() {
                self.history.push(old)
            }
            self.current = Some(self.source[self.order[i]].clone());
            self.cursor = i + 1;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_duplicates_and_source_survive_restart() {
        let mut q = Queue::default();
        q.start(vec!["1".into(), "2".into(), "3".into()], Some(0));
        q.enqueue(vec!["x".into(), "x".into()]);
        let (a, b) = (q.manual[0].key, q.manual[1].key);
        q.move_before(b, a);
        q.remove(a);
        q.shuffle(true);
        let mut restored: Queue = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
        restored.advance();
        assert_eq!(restored.current.as_ref().unwrap().key, b);
        restored.shuffle(false);
        restored.advance();
        assert_eq!(restored.current.as_ref().unwrap().id, "2");
        restored.previous();
        assert_eq!(restored.current.as_ref().unwrap().key, b);
    }
}
