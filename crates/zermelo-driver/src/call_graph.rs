use zermelo_mir::Runs;

/// A directed graph with numbered nodes. An edge is a call or a jump.
#[derive(Default)]
pub struct Graph {
    edges: Vec<Vec<Edge>>,
}

#[derive(Clone, Copy)]
pub struct Edge {
    pub target: usize,
    /// How often the edge can run in one run of its source node.
    pub runs: Runs,
}

impl Graph {
    pub fn add_node(&mut self) -> usize {
        self.edges.push(Vec::new());
        self.edges.len() - 1
    }

    pub fn add_edge(&mut self, source: usize, edge: Edge) {
        self.edges[source].push(edge);
    }

    /// Returns how often each node can run if node 0 runs one time. All nodes
    /// must be reachable from node 0.
    pub fn runs(&self) -> Vec<Runs> {
        let component = self.components();
        let mut runs = vec![Runs::AtMostOnce; self.edges.len()];
        let mut entered = vec![false; self.edges.len()];
        // Components have a smaller number than the components that reach
        // them, so the callers of a component come first.
        let mut order: Vec<usize> = (0..self.edges.len()).collect();
        order.sort_by_key(|&node| std::cmp::Reverse(component[node]));

        // `runs` and `entered` use the number of the component.
        for (node, in_cycle) in self.cycles().into_iter().enumerate() {
            if in_cycle {
                runs[component[node]] = Runs::MaybeRepeated;
            }
        }
        for &node in &order {
            for edge in &self.edges[node] {
                let (from, to) = (component[node], component[edge.target]);
                if from == to {
                    continue;
                }
                let again = std::mem::replace(&mut entered[to], true);
                let repeated =
                    again || runs[from] == Runs::MaybeRepeated || edge.runs == Runs::MaybeRepeated;
                if repeated {
                    runs[to] = Runs::MaybeRepeated;
                }
            }
        }
        component.iter().map(|&number| runs[number]).collect()
    }

    /// Returns, for each node, if a path leads from the node back to it.
    pub fn cycles(&self) -> Vec<bool> {
        let component = self.components();
        let mut in_cycle = vec![false; self.edges.len()];
        for (node, edges) in self.edges.iter().enumerate() {
            if edges
                .iter()
                .any(|edge| component[edge.target] == component[node])
            {
                in_cycle[component[node]] = true;
            }
        }
        component.iter().map(|&number| in_cycle[number]).collect()
    }

    /// Returns the number of the strongly connected component of each node
    /// (Tarjan). The function does not use recursion, because call graphs can
    /// be deep.
    fn components(&self) -> Vec<usize> {
        const UNSEEN: usize = usize::MAX;
        let count = self.edges.len();
        let mut index = vec![UNSEEN; count];
        let mut low = vec![0; count];
        let mut component = vec![UNSEEN; count];
        let (mut next_index, mut next_component) = (0, 0);
        let mut open = Vec::new();
        let mut work: Vec<(usize, usize)> = Vec::new();
        for start in 0..count {
            if index[start] != UNSEEN {
                continue;
            }
            work.push((start, 0));
            while let Some((node, edge)) = work.pop() {
                if edge == 0 {
                    index[node] = next_index;
                    low[node] = next_index;
                    next_index += 1;
                    open.push(node);
                }
                if let Some(&Edge { target, .. }) = self.edges[node].get(edge) {
                    work.push((node, edge + 1));
                    if index[target] == UNSEEN {
                        work.push((target, 0));
                    } else if component[target] == UNSEEN {
                        low[node] = low[node].min(index[target]);
                    }
                    continue;
                }
                if low[node] == index[node] {
                    while let Some(member) = open.pop() {
                        component[member] = next_component;
                        if member == node {
                            break;
                        }
                    }
                    next_component += 1;
                }
                if let Some(&(parent, _)) = work.last() {
                    low[parent] = low[parent].min(low[node]);
                }
            }
        }
        component
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(nodes: usize, edges: &[(usize, usize, Runs)]) -> Vec<Runs> {
        let mut graph = Graph::default();
        for _ in 0..nodes {
            graph.add_node();
        }
        for &(source, target, runs) in edges {
            graph.add_edge(source, Edge { target, runs });
        }
        graph.runs()
    }

    const ONE: Runs = Runs::AtMostOnce;
    const MANY: Runs = Runs::MaybeRepeated;

    #[test]
    fn a_chain_runs_once_and_a_loop_repeats_what_follows() {
        assert_eq!(runs(3, &[(0, 1, ONE), (1, 2, ONE)]), [ONE, ONE, ONE]);
        assert_eq!(
            runs(4, &[(0, 1, MANY), (1, 2, ONE), (0, 3, ONE)]),
            [ONE, MANY, MANY, ONE]
        );
    }

    #[test]
    fn two_paths_repeat_a_node() {
        let edges = [(0, 1, ONE), (0, 2, ONE), (1, 3, ONE), (2, 3, ONE)];
        assert_eq!(runs(4, &edges), [ONE, ONE, ONE, MANY]);
        assert_eq!(runs(2, &[(0, 1, ONE), (0, 1, ONE)]), [ONE, MANY]);
    }

    #[test]
    fn recursion_repeats_the_cycle_and_what_it_calls() {
        let edges = [(0, 1, ONE), (1, 2, ONE), (2, 1, ONE), (2, 3, ONE)];
        assert_eq!(runs(4, &edges), [ONE, MANY, MANY, MANY]);
        assert_eq!(runs(2, &[(0, 1, ONE), (1, 1, ONE)]), [ONE, MANY]);
    }
}
