//! Incremental topological order for instantaneous edges.

use std::collections::{HashMap, HashSet};

use crate::{LinkKey, NodeKey, Vertex, patch::PlanError};

struct Edge<'a> {
    target: usize,
    link: &'a LinkKey,
}

pub(super) struct Topology<'a> {
    index: HashMap<Vertex<'a>, usize>,
    edges: Vec<Vec<Edge<'a>>>,
    order: Vec<usize>,
    rank: Vec<usize>,
}

impl<'a> Topology<'a> {
    pub(super) fn new(
        nodes: impl Iterator<Item = &'a NodeKey>,
        links: impl Iterator<Item = (&'a LinkKey, Vertex<'a>, Vertex<'a>)>,
    ) -> Result<Self, PlanError> {
        let Indexed { index, edges } = Indexed::new(nodes, links);
        let order = initial_order(&edges, &mut [])?;
        let mut rank = vec![0; order.len()];
        for (position, &node) in order.iter().enumerate() {
            rank[node] = position;
        }
        Ok(Self {
            index,
            edges,
            order,
            rank,
        })
    }

    pub(super) fn insert(&mut self, link: &'a LinkKey) -> Result<(), PlanError> {
        let source = self.index[&Vertex(&link.output.node, None)];
        let target = self.index[&Vertex(&link.input.node, None)];
        let low = self.rank[target];
        let high = self.rank[source];

        if low == high {
            return Err(PlanError::InstantaneousCycle {
                path: vec![link.clone()],
            });
        }
        if low < high {
            // Only successors of the target already at or before the source can close a
            // cycle or need to move. Keep their relative order and move them after the source.
            let mut incoming = HashMap::from([(target, None)]);
            let mut pending = vec![target];
            while let Some(node) = pending.pop() {
                for edge in &self.edges[node] {
                    if edge.target == source {
                        incoming.insert(source, Some((node, edge.link)));
                        return Err(cycle(link, source, target, |node| incoming[&node]));
                    }
                    if self.rank[edge.target] <= high
                        && let std::collections::hash_map::Entry::Vacant(entry) =
                            incoming.entry(edge.target)
                    {
                        entry.insert(Some((node, edge.link)));
                        pending.push(edge.target);
                    }
                }
            }
            let (stay, move_after): (Vec<_>, Vec<_>) = self.order[low..=high]
                .iter()
                .copied()
                .partition(|node| !incoming.contains_key(node));
            for (offset, node) in stay.into_iter().chain(move_after).enumerate() {
                self.rank[node] = low + offset;
                self.order[low + offset] = node;
            }
        }
        self.edges[source].push(Edge { target, link });
        Ok(())
    }
}

struct Indexed<'a> {
    index: HashMap<Vertex<'a>, usize>,
    edges: Vec<Vec<Edge<'a>>>,
}

impl<'a> Indexed<'a> {
    fn new(
        nodes: impl Iterator<Item = &'a NodeKey>,
        links: impl Iterator<Item = (&'a LinkKey, Vertex<'a>, Vertex<'a>)>,
    ) -> Self {
        let mut index: HashMap<_, _> = nodes
            .enumerate()
            .map(|(i, key)| (Vertex(key, None), i))
            .collect();
        let mut edges: Vec<_> = (0..index.len()).map(|_| Vec::new()).collect();
        for (link, out, input) in links {
            let mut get = |vertex| {
                let next = index.len();
                *index.entry(vertex).or_insert_with(|| {
                    edges.push(Vec::new());
                    next
                })
            };
            let source = get(out);
            let target = get(input);
            edges[source].push(Edge { target, link });
        }
        Self { index, edges }
    }
}

/// O(V + E) expected time and space. Use the same traversal to reject
/// existing cycles and accumulate reachability to one stable source.
pub(super) fn reaches_source<'a>(
    nodes: impl Iterator<Item = &'a NodeKey>,
    links: impl Iterator<Item = (&'a LinkKey, Vertex<'a>, Vertex<'a>)>,
    source: &NodeKey,
) -> Result<HashSet<&'a NodeKey>, PlanError> {
    let Indexed { index, edges } = Indexed::new(nodes, links);
    let mut reaches = vec![false; edges.len()];
    reaches[index[&Vertex(source, None)]] = true;
    initial_order(&edges, &mut reaches)?;
    Ok(index
        .into_iter()
        .filter_map(|(Vertex(key, member), i)| (member.is_none() && reaches[i]).then_some(key))
        .collect())
}

// An explicit stack avoids recursion on large PipeWire snapshots.
fn initial_order<'a>(
    edges: &[Vec<Edge<'a>>],
    reaches: &mut [bool],
) -> Result<Vec<usize>, PlanError> {
    #[derive(PartialEq, Eq, Clone, Copy)]
    enum Visit {
        Unseen,
        Active,
        Done,
    }

    let mut marks = vec![Visit::Unseen; edges.len()];
    let mut incoming = vec![None; edges.len()];
    let mut order = Vec::with_capacity(edges.len());
    let mut stack = Vec::new();
    for root in 0..edges.len() {
        if marks[root] != Visit::Unseen {
            continue;
        }
        marks[root] = Visit::Active;
        stack.push((root, edges[root].iter()));
        while let Some((node, children)) = stack.last_mut() {
            if let Some(edge) = children.next() {
                match marks[edge.target] {
                    Visit::Active => {
                        return Err(cycle(edge.link, *node, edge.target, |node| incoming[node]));
                    }
                    Visit::Unseen => {
                        marks[edge.target] = Visit::Active;
                        incoming[edge.target] = Some((*node, edge.link));
                        stack.push((edge.target, edges[edge.target].iter()));
                    }
                    Visit::Done => {
                        if reaches.get(edge.target) == Some(&true) {
                            reaches[*node] = true;
                        }
                    }
                }
            } else {
                marks[*node] = Visit::Done;
                order.push(*node);
                let inherited = reaches.get(*node) == Some(&true);
                stack.pop();
                if inherited && let Some((parent, _)) = stack.last() {
                    reaches[*parent] = true;
                }
            }
        }
    }
    order.reverse();
    Ok(order)
}

fn cycle<'a>(
    closing: &LinkKey,
    mut cursor: usize,
    target: usize,
    incoming: impl Fn(usize) -> Option<(usize, &'a LinkKey)>,
) -> PlanError {
    let mut path = Vec::new();
    while cursor != target {
        let (parent, edge) = incoming(cursor).expect("cycle has a predecessor");
        path.push(edge.clone());
        cursor = parent;
    }
    path.push(closing.clone());
    path.reverse();
    PlanError::InstantaneousCycle { path }
}
