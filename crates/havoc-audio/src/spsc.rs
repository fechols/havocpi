//! A lock-free single-producer, single-consumer ring for `Copy` items: the simulation pushes sound
//! events, the audio thread pops them; the music decoder pushes frames, the mixer pops them. No
//! allocation after construction, no blocking, no dependency.
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Shared<T> {
    buffer: Box<[std::cell::UnsafeCell<T>]>,
    head: AtomicUsize, // next slot to read
    tail: AtomicUsize, // next slot to write
}

// SAFETY: the producer writes slots in [tail, head + capacity) and the consumer reads slots in
// [head, tail); the atomics with Release/Acquire ordering hand each slot over exactly once.
unsafe impl<T: Copy + Send> Send for Shared<T> {}
// SAFETY: as above; the two halves never touch the same slot at the same time.
unsafe impl<T: Copy + Send> Sync for Shared<T> {}

pub struct Producer<T: Copy> {
    shared: Arc<Shared<T>>,
}

pub struct Consumer<T: Copy> {
    shared: Arc<Shared<T>>,
}

/// A ring holding up to `capacity` items (rounded up to a power of two).
pub fn ring<T: Copy + Default + Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let capacity = capacity.max(2).next_power_of_two();
    let buffer: Vec<std::cell::UnsafeCell<T>> = (0..capacity).map(|_| std::cell::UnsafeCell::new(T::default())).collect();
    let shared = Arc::new(Shared { buffer: buffer.into_boxed_slice(), head: AtomicUsize::new(0), tail: AtomicUsize::new(0) });
    (Producer { shared: shared.clone() }, Consumer { shared })
}

impl<T: Copy> Producer<T> {
    /// Pushes an item; `false` when the ring is full (the item is dropped).
    pub fn push(&mut self, item: T) -> bool {
        let s = &self.shared;
        let tail = s.tail.load(Ordering::Relaxed);
        let head = s.head.load(Ordering::Acquire);
        if tail.wrapping_sub(head) >= s.buffer.len() {
            return false;
        }
        // SAFETY: slot `tail` is not readable by the consumer until the Release store below.
        unsafe { *s.buffer[tail & (s.buffer.len() - 1)].get() = item };
        s.tail.store(tail.wrapping_add(1), Ordering::Release);
        true
    }

    pub fn free(&self) -> usize {
        let s = &self.shared;
        s.buffer.len() - s.tail.load(Ordering::Relaxed).wrapping_sub(s.head.load(Ordering::Acquire))
    }
}

impl<T: Copy> Consumer<T> {
    pub fn pop(&mut self) -> Option<T> {
        let s = &self.shared;
        let head = s.head.load(Ordering::Relaxed);
        let tail = s.tail.load(Ordering::Acquire);
        if head == tail {
            return None;
        }
        // SAFETY: slot `head` was published by the producer's Release store and is not written again
        // until the Release store below frees it.
        let item = unsafe { *s.buffer[head & (s.buffer.len() - 1)].get() };
        s.head.store(head.wrapping_add(1), Ordering::Release);
        Some(item)
    }

    pub fn len(&self) -> usize {
        let s = &self.shared;
        s.tail.load(Ordering::Acquire).wrapping_sub(s.head.load(Ordering::Relaxed))
    }

    pub fn is_empty(&self) -> bool { self.len() == 0 }

    /// Items the ring can hold.
    pub fn capacity(&self) -> usize { self.shared.buffer.len() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_cross_in_order_and_the_ring_refuses_overflow() {
        let (mut p, mut c) = ring::<u32>(4);
        assert!(c.pop().is_none());
        for i in 0..4 {
            assert!(p.push(i), "{i}");
        }
        assert!(!p.push(99), "full");
        assert_eq!(p.free(), 0);
        for i in 0..4 {
            assert_eq!(c.pop(), Some(i));
        }
        assert!(c.is_empty());
        assert!(p.push(7) && c.pop() == Some(7));
    }

    #[test]
    fn a_producer_thread_and_a_consumer_thread_agree() {
        let (mut p, mut c) = ring::<u64>(64);
        let producer = std::thread::spawn(move || {
            let mut i = 0u64;
            while i < 10_000 {
                if p.push(i) {
                    i += 1;
                } else {
                    std::thread::yield_now();
                }
            }
        });
        let mut expected = 0u64;
        while expected < 10_000 {
            if let Some(v) = c.pop() {
                assert_eq!(v, expected);
                expected += 1;
            } else {
                std::thread::yield_now();
            }
        }
        producer.join().unwrap();
    }
}
