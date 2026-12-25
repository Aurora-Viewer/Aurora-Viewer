//! Things that wait for whoever needs one next.

/// The last one given back is the next one taken: so what nobody needs is always the same.
pub struct Waiting<T> {
    all: Vec<T>,
    /// The fewest that there were at once since [`Waiting::unused`] was last asked.
    unused: usize,
}

impl<T> Waiting<T> {
    pub const fn new() -> Self {
        Waiting {
            all: Vec::new(),
            unused: 0,
        }
    }

    pub fn take(&mut self) -> Option<T> {
        let last = self.all.pop();
        self.unused = self.unused.min(self.all.len());
        last
    }

    pub fn put(&mut self, thing: T) {
        self.all.push(thing)
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// Those that nobody has needed since this was last asked.
    pub fn unused(&mut self) -> Vec<T> {
        let gone = self.all.drain(..self.unused).collect();
        self.unused = self.all.len();
        gone
    }

    pub fn all(&mut self) -> Vec<T> {
        self.unused = 0;
        std::mem::take(&mut self.all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_has_served_since_the_last_time_stays() {
        let mut waiting = Waiting::new();
        (1..=5).for_each(|thing| waiting.put(thing));
        assert_eq!(waiting.unused(), [], "they have just come");
        let [a, b] = [waiting.take(), waiting.take()].map(|thing| thing.expect("there are five"));
        assert_eq!([a, b], [5, 4]);
        waiting.put(b);
        waiting.put(a);
        assert_eq!(waiting.unused(), [1, 2, 3]);
        assert_eq!(waiting.unused(), [4, 5]);
        assert_eq!(waiting.take(), None);
        waiting.put(6);
        assert_eq!(waiting.unused(), []);
        assert_eq!(waiting.all(), [6]);
        assert_eq!((waiting.len(), waiting.unused()), (0, vec![]));
    }
}
