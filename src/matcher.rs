use crate::{Direction, MAX_DIRECTIONS};
use std::sync::Arc;

/// Why a pattern cannot be registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatternError {
    /// The pattern has no directions.
    Empty,
    /// The pattern has more than [`MAX_DIRECTIONS`] directions.
    TooLong,
    /// Two directions in a row are the same, which a stroke cannot produce.
    RepeatedDirection {
        /// The position of the second one.
        index: usize,
    },
}
impl std::fmt::Display for PatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("a pattern needs at least one direction"),
            Self::TooLong => f.write_str("a pattern can have at most 4096 directions"),
            Self::RepeatedDirection { index } => {
                write!(f, "direction {index} repeats the one before it")
            }
        }
    }
}
impl std::error::Error for PatternError {}

/// Checks whether a pattern can be registered.
pub fn validate_pattern(pattern: &[Direction]) -> Result<(), PatternError> {
    if pattern.is_empty() {
        return Err(PatternError::Empty);
    }
    if pattern.len() > MAX_DIRECTIONS {
        return Err(PatternError::TooLong);
    }
    if let Some(index) = pattern.windows(2).position(|pair| pair[0] == pair[1]) {
        return Err(PatternError::RepeatedDirection { index: index + 1 });
    }
    Ok(())
}

/// The registered patterns. Cloning is cheap, and a clone keeps its patterns when the
/// original changes.
#[derive(Clone)]
pub struct Matcher {
    pub(crate) storage: Arc<Trie>,
}
impl Default for Matcher {
    fn default() -> Self {
        Self {
            storage: Arc::new(Trie::new()),
        }
    }
}
impl Matcher {
    /// Registers a pattern under an identifier of your choice, replacing an earlier one.
    /// Patterns longer than [`Options::max_directions`](crate::Options::max_directions) never match.
    pub fn register(&mut self, pattern: &[Direction], identifier: u64) -> Result<(), PatternError> {
        *self.entry(pattern)? = Some(identifier);
        Ok(())
    }
    /// Registers a pattern unless it already exists. Returns the identifier it has now.
    pub fn register_if_absent(
        &mut self,
        pattern: &[Direction],
        identifier: u64,
    ) -> Result<u64, PatternError> {
        Ok(*self.entry(pattern)?.get_or_insert(identifier))
    }
    fn entry(&mut self, pattern: &[Direction]) -> Result<&mut Option<u64>, PatternError> {
        validate_pattern(pattern)?;
        Ok(Arc::make_mut(&mut self.storage).entry(pattern))
    }
    /// Removes a pattern and returns its identifier.
    pub fn remove(&mut self, pattern: &[Direction]) -> Option<u64> {
        if pattern.is_empty() {
            return None;
        }
        let removal = self.storage.removal(pattern)?;
        let storage = Arc::make_mut(&mut self.storage);
        let value = storage.nodes[removal.terminal].terminal.take();
        if let Some((ancestor, offset)) = removal.suffix {
            storage.prune_suffix(ancestor, &pattern[offset..]);
        }
        value
    }
    /// Remove every registration and release this matcher's trie storage.
    /// Existing snapshots remain valid and independently mutable.
    pub fn clear(&mut self) {
        self.storage = Arc::new(Trie::new());
    }
    /// Look up an exact pattern. Empty input and unmatched prefixes return none.
    pub fn match_pattern(&self, pattern: &[Direction]) -> Option<u64> {
        let mut cursor = 0;
        for &direction in pattern {
            cursor = self.storage.advance(cursor, direction)?;
        }
        self.storage.nodes[cursor].terminal
    }
    /// Whether no nonempty pattern has been registered.
    pub fn is_empty(&self) -> bool {
        self.storage.is_empty()
    }
}

#[derive(Clone, Default)]
pub(crate) struct Node {
    pub(crate) children: [Option<usize>; 4],
    pub(crate) terminal: Option<u64>,
}

#[derive(Clone)]
pub(crate) struct Trie {
    pub(crate) nodes: Vec<Node>,
    free: Vec<usize>,
}

struct Removal {
    terminal: usize,
    suffix: Option<(usize, usize)>,
}

impl Trie {
    pub(crate) fn new() -> Self {
        Self {
            nodes: vec![Node::default()],
            free: vec![],
        }
    }
    pub(crate) fn is_empty(&self) -> bool {
        self.nodes[0].children.iter().all(Option::is_none) && self.nodes[0].terminal.is_none()
    }
    fn entry(&mut self, directions: &[Direction]) -> &mut Option<u64> {
        let mut cursor = 0;
        for &direction in directions {
            let index = direction as usize - 1;
            cursor = if let Some(child) = self.nodes[cursor].children[index] {
                child
            } else {
                let child = self.free.pop().unwrap_or_else(|| {
                    self.nodes.push(Node::default());
                    self.nodes.len() - 1
                });
                self.nodes[cursor].children[index] = Some(child);
                child
            };
        }
        &mut self.nodes[cursor].terminal
    }
    fn removal(&self, directions: &[Direction]) -> Option<Removal> {
        let mut cursor = 0;
        let mut suffix = (0, 0);
        for (offset, &direction) in directions.iter().enumerate() {
            let node = &self.nodes[cursor];
            let slot = direction as usize - 1;
            let child = node.children[slot]?;
            // The removed path cannot prune through another registration or a branch.
            if node.terminal.is_some() || node.children.iter().flatten().nth(1).is_some() {
                suffix = (cursor, offset);
            }
            cursor = child;
        }
        let node = &self.nodes[cursor];
        node.terminal?;
        Some(Removal {
            terminal: cursor,
            suffix: node.children.iter().all(Option::is_none).then_some(suffix),
        })
    }
    fn prune_suffix(&mut self, mut cursor: usize, directions: &[Direction]) {
        for &direction in directions {
            let slot = direction as usize - 1;
            cursor = self.nodes[cursor].children[slot]
                .take()
                .expect("removal follows a verified suffix");
            self.free.push(cursor);
        }
    }
    pub(crate) fn advance(&self, cursor: usize, direction: Direction) -> Option<usize> {
        self.nodes[cursor].children[direction as usize - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removal_preserves_prefixes_descendants_and_snapshots() {
        let mut matcher = Matcher::default();
        matcher.register(&[Direction::Up], 0).unwrap();
        matcher
            .register(&[Direction::Up, Direction::Right], u64::MAX)
            .unwrap();
        matcher.register(&[Direction::Down], 42).unwrap();
        let snapshot = matcher.clone();
        assert_eq!(matcher.remove(&[Direction::Up]), Some(0));
        assert_eq!(matcher.match_pattern(&[Direction::Up]), None);
        assert_eq!(
            matcher.match_pattern(&[Direction::Up, Direction::Right]),
            Some(u64::MAX)
        );
        assert_eq!(matcher.remove(&[Direction::Up]), None);
        assert_eq!(matcher.remove(&[]), None);
        assert_eq!(snapshot.match_pattern(&[Direction::Up]), Some(0));
        assert_eq!(
            matcher.remove(&[Direction::Up, Direction::Right]),
            Some(u64::MAX)
        );
        assert_eq!(matcher.match_pattern(&[Direction::Down]), Some(42));
        matcher.clear();
        assert!(matcher.is_empty());
        assert_eq!(snapshot.match_pattern(&[Direction::Down]), Some(42));
        matcher.register(&[Direction::Right], 7).unwrap();
        assert_eq!(matcher.match_pattern(&[Direction::Right]), Some(7));
    }

    #[test]
    fn registration_churn_reuses_vacated_storage_and_deep_removal_is_iterative() {
        let mut matcher = Matcher::default();
        for index in 0..1000 {
            let direction = [
                Direction::Up,
                Direction::Down,
                Direction::Left,
                Direction::Right,
            ][index % 4];
            matcher.register(&[direction], index as u64).unwrap();
            assert_eq!(matcher.remove(&[direction]), Some(index as u64));
        }
        assert!(matcher.is_empty());
        assert_eq!(matcher.storage.nodes.len(), 2);
        let deep: Vec<_> = (0..4096)
            .map(|i| {
                if i % 2 == 0 {
                    Direction::Right
                } else {
                    Direction::Down
                }
            })
            .collect();
        matcher.register(&deep, 9).unwrap();
        assert_eq!(matcher.remove(&deep), Some(9));
        assert!(matcher.is_empty());
        matcher.clear();
        assert_eq!(matcher.storage.nodes.len(), 1);
    }
}
