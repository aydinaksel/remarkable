use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::reader::{CrdtId, LinesProblem};

pub struct SequenceLink {
    pub item_id: CrdtId,
    pub left_id: CrdtId,
    pub right_id: CrdtId,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Node {
    Start,
    Item(CrdtId),
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReadyKey {
    rank: u8,
    author_descending: Reverse<u8>,
    sequence: u64,
}

impl Node {
    fn ready_key(self) -> ReadyKey {
        let (rank, item) = match self {
            Self::Start => (0, CrdtId::END_MARKER),
            Self::Item(item) => (1, item),
            Self::End => (2, CrdtId::END_MARKER),
        };
        ReadyKey {
            rank,
            author_descending: Reverse(item.author),
            sequence: item.sequence,
        }
    }
}

pub fn ordered(links: &[SequenceLink]) -> Result<Vec<CrdtId>, LinesProblem> {
    let known: HashSet<CrdtId> = links.iter().map(|link| link.item_id).collect();
    if known.is_empty() {
        return Ok(Vec::new());
    }
    let side = |id: CrdtId, outside: Node| {
        if id != CrdtId::END_MARKER && known.contains(&id) {
            Node::Item(id)
        } else {
            outside
        }
    };

    let mut waiting_on: HashMap<Node, usize> = HashMap::from([(Node::Start, 0), (Node::End, 0)]);
    let mut followers: HashMap<Node, Vec<Node>> = HashMap::new();
    for link in links {
        let item = Node::Item(link.item_id);
        let left = side(link.left_id, Node::Start);
        let right = side(link.right_id, Node::End);
        for node in [item, left, right] {
            waiting_on.entry(node).or_insert(0);
        }
        for (before, after) in [(left, item), (item, right)] {
            followers.entry(before).or_default().push(after);
            if let Some(count) = waiting_on.get_mut(&after) {
                *count = count.saturating_add(1);
            }
        }
    }

    let mut ready: BinaryHeap<Reverse<Node>> = waiting_on
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(node, _)| Reverse(*node))
        .collect();
    let mut sequence = Vec::with_capacity(known.len());
    while let Some(Reverse(node)) = ready.pop() {
        match node {
            Node::End => break,
            Node::Item(item) => sequence.push(item),
            Node::Start => {}
        }
        for follower in followers.get(&node).into_iter().flatten() {
            if let Some(count) = waiting_on.get_mut(follower) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    ready.push(Reverse(*follower));
                }
            }
        }
    }

    let unresolved = waiting_on
        .iter()
        .any(|(node, count)| *count > 0 && *node != Node::End);
    if unresolved {
        return Err(LinesProblem::CyclicOrder);
    }
    Ok(sequence)
}

impl PartialOrd for Node {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Node {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ready_key().cmp(&other.ready_key())
    }
}

#[cfg(test)]
mod tests {
    use super::{SequenceLink, ordered};
    use crate::lines::reader::{CrdtId, LinesProblem};

    fn id(author: u8, sequence: u64) -> CrdtId {
        CrdtId { author, sequence }
    }

    fn link(item: CrdtId, left: CrdtId, right: CrdtId) -> SequenceLink {
        SequenceLink {
            item_id: item,
            left_id: left,
            right_id: right,
        }
    }

    #[test]
    fn concurrent_inserts_put_the_higher_author_first_as_the_tablet_does() {
        let end = CrdtId::END_MARKER;
        let links = [
            link(id(1, 1), end, end),
            link(id(1, 2), id(1, 1), end),
            link(id(2, 1), id(1, 1), id(1, 2)),
            link(id(1, 3), id(1, 1), id(1, 2)),
        ];

        assert_eq!(
            ordered(&links),
            Ok(vec![id(1, 1), id(2, 1), id(1, 3), id(1, 2)])
        );
    }

    #[test]
    fn a_cycle_is_refused() {
        let links = [
            link(id(1, 1), id(1, 2), CrdtId::END_MARKER),
            link(id(1, 2), id(1, 1), CrdtId::END_MARKER),
        ];

        assert_eq!(ordered(&links), Err(LinesProblem::CyclicOrder));
    }
}
