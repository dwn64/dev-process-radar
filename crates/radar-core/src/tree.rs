//! Process tree construction with PID-namespace isolation (`ProcessOrigin`),
//! creation-time PID-reuse guards, cycle protection, and bottom-up tree-kill traversal.

use std::collections::{HashMap, HashSet};

use crate::model::{ProcessIdentity, ProcessInfo, ProcessOrigin};

/// Tolerance for minor OS clock jitter when verifying that a parent started before its child.
const PARENT_START_JITTER_MS: u64 = 2_000;

/// One flattened row emitted by [`ProcessTree::flatten_with_depth`] for tree-view rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TreeRow {
    /// Index into the slice passed to [`ProcessTree::build`].
    pub index: usize,
    /// Nesting depth (`0` for top-level roots).
    pub depth: usize,
    /// Whether this node has one or more children in the tree.
    pub has_children: bool,
    /// Total number of descendants in this node's subtree.
    pub descendant_count: usize,
}

/// Parent-child hierarchy built over a slice of [`ProcessInfo`] records.
#[derive(Debug, Clone, Default)]
pub struct ProcessTree {
    /// Maps `(origin, pid)` -> index in the original slice.
    index_by_key: HashMap<(ProcessOrigin, u32), usize>,
    /// Children indices for each node index.
    children: Vec<Vec<usize>>,
    /// Parent index (if parent exists in the same origin and passes PID-reuse validation).
    parent: Vec<Option<usize>>,
    /// Top-level root indices.
    roots: Vec<usize>,
    /// Cached identities for safe post-order tree-kill lookups.
    identities: Vec<ProcessIdentity>,
    /// Precomputed descendant count for each node (O(1) lookup).
    descendant_counts: Vec<usize>,
    /// Precomputed inclusive subtree RSS/working-set bytes for each node (O(1) lookup).
    subtree_memory: Vec<u64>,
    /// Precomputed inclusive subtree CPU percentage for each node (O(1) lookup).
    subtree_cpu: Vec<f32>,
}

impl ProcessTree {
    /// Build a process tree from a slice of owned processes without cloning records.
    pub fn build(processes: &[ProcessInfo]) -> Self {
        let refs: Vec<&ProcessInfo> = processes.iter().collect();
        Self::build_refs(&refs)
    }

    /// Build a process tree directly from borrowed `&ProcessInfo` references (zero `ProcessInfo` clones).
    pub fn build_refs(processes: &[&ProcessInfo]) -> Self {
        let n = processes.len();
        let mut index_by_key: HashMap<(ProcessOrigin, u32), usize> = HashMap::with_capacity(n);
        let mut identities = Vec::with_capacity(n);

        for (i, &p) in processes.iter().enumerate() {
            index_by_key.insert((p.origin.clone(), p.pid), i);
            identities.push(p.identity());
        }

        let mut parent: Vec<Option<usize>> = vec![None; n];
        for (i, &child) in processes.iter().enumerate() {
            if child.ppid == 0 || child.ppid == child.pid {
                continue;
            }
            if let Some(&p_idx) = index_by_key.get(&(child.origin.clone(), child.ppid)) {
                let candidate_parent = processes[p_idx];
                if parent_started_before_child(candidate_parent, child) {
                    parent[i] = Some(p_idx);
                }
            }
        }

        // Break any cycles in O(n) by severing the cycle-closing parent edge inside the cycle
        // itself so non-cyclic descendants feeding into the cycle retain their parent link.
        let mut visit_state = vec![0u8; n]; // 0 = unvisited, 1 = on active path, 2 = cycle-free
        let mut path = Vec::new();
        for start in 0..n {
            if visit_state[start] != 0 {
                continue;
            }
            path.clear();
            let mut cur = Some(start);
            while let Some(node) = cur {
                match visit_state[node] {
                    0 => {
                        visit_state[node] = 1;
                        path.push(node);
                        cur = parent[node];
                    }
                    1 => {
                        if let Some(&prev) = path.last() {
                            parent[prev] = None;
                        }
                        break;
                    }
                    _ => break,
                }
            }
            for &node in &path {
                visit_state[node] = 2;
            }
        }

        let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut roots = Vec::new();
        for (i, p_opt) in parent.iter().enumerate() {
            if let Some(p_idx) = p_opt {
                children[*p_idx].push(i);
            } else {
                roots.push(i);
            }
        }

        // Iterative post-order pass precomputes descendant counts and subtree telemetry in O(n).
        let mut descendant_counts = vec![0usize; n];
        let mut subtree_memory = vec![0u64; n];
        let mut subtree_cpu = vec![0.0f32; n];
        let mut stack: Vec<(usize, bool)> = Vec::new();
        for &root in &roots {
            stack.push((root, false));
            while let Some((node, expanded)) = stack.pop() {
                if !expanded {
                    stack.push((node, true));
                    for &child in &children[node] {
                        stack.push((child, false));
                    }
                } else {
                    let mut desc = 0usize;
                    let mut mem = processes[node].memory_bytes;
                    let mut cpu = processes[node].cpu_percent;
                    for &child in &children[node] {
                        desc = desc.saturating_add(1).saturating_add(descendant_counts[child]);
                        mem = mem.saturating_add(subtree_memory[child]);
                        cpu += subtree_cpu[child];
                    }
                    descendant_counts[node] = desc;
                    subtree_memory[node] = mem;
                    subtree_cpu[node] = cpu;
                }
            }
        }

        Self {
            index_by_key,
            children,
            parent,
            roots,
            identities,
            descendant_counts,
            subtree_memory,
            subtree_cpu,
        }
    }

    /// Top-level root indices into the original slice.
    pub fn roots(&self) -> &[usize] {
        &self.roots
    }

    /// Direct child indices of a given node index.
    pub fn child_indices(&self, index: usize) -> &[usize] {
        self.children.get(index).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Parent index of a given node index, if present in the tree.
    pub fn parent_index(&self, index: usize) -> Option<usize> {
        self.parent.get(index).copied().flatten()
    }

    /// Look up a node index by `(origin, pid)`.
    pub fn index_of(&self, origin: &ProcessOrigin, pid: u32) -> Option<usize> {
        self.index_by_key.get(&(origin.clone(), pid)).copied()
    }

    /// Direct children of `(origin, pid)` from the original slice.
    pub fn children_of<'a>(
        &self,
        processes: &'a [ProcessInfo],
        origin: &ProcessOrigin,
        pid: u32,
    ) -> Vec<&'a ProcessInfo> {
        let Some(idx) = self.index_of(origin, pid) else {
            return Vec::new();
        };
        self.children[idx]
            .iter()
            .filter_map(|&c| processes.get(c))
            .collect()
    }

    /// Direct children of `(origin, pid)` from a borrowed slice built with [`Self::build_refs`].
    pub fn children_of_refs<'a>(
        &self,
        processes: &[&'a ProcessInfo],
        origin: &ProcessOrigin,
        pid: u32,
    ) -> Vec<&'a ProcessInfo> {
        let Some(idx) = self.index_of(origin, pid) else {
            return Vec::new();
        };
        self.children[idx]
            .iter()
            .filter_map(|&c| processes.get(c).copied())
            .collect()
    }

    /// Precomputed identity for `idx` in the original process slice.
    pub fn identity_at(&self, idx: usize) -> Option<&ProcessIdentity> {
        self.identities.get(idx)
    }

    /// Precomputed O(1) descendant count for `idx`.
    pub fn descendant_count_by_index(&self, idx: usize) -> usize {
        self.descendant_counts.get(idx).copied().unwrap_or(0)
    }

    /// Precomputed O(1) descendant count for `(origin, pid)`.
    pub fn descendant_count(&self, origin: &ProcessOrigin, pid: u32) -> usize {
        self.index_of(origin, pid)
            .map_or(0, |i| self.descendant_count_by_index(i))
    }

    /// Precomputed O(1) inclusive subtree memory (bytes) for `idx`.
    pub fn subtree_memory_by_index(&self, idx: usize) -> u64 {
        self.subtree_memory.get(idx).copied().unwrap_or(0)
    }

    /// Return the target process and all of its descendants in **bottom-up (post-order)**
    /// sequence (deepest children first, target root last).
    ///
    /// Each returned [`ProcessIdentity`] carries `start_time_ticks` so executors can verify
    /// PID-reuse safety before terminating each process.
    pub fn descendants_postorder(
        &self,
        origin: &ProcessOrigin,
        root_pid: u32,
    ) -> Vec<ProcessIdentity> {
        let Some(root_idx) = self.index_of(origin, root_pid) else {
            return Vec::new();
        };

        let mut out = Vec::new();
        let mut visited = HashSet::new();
        self.collect_postorder(root_idx, &mut visited, &mut out);
        out
    }

    fn collect_postorder(
        &self,
        idx: usize,
        visited: &mut HashSet<usize>,
        out: &mut Vec<ProcessIdentity>,
    ) {
        if !visited.insert(idx) {
            return;
        }
        for &child in &self.children[idx] {
            self.collect_postorder(child, visited, out);
        }
        out.push(self.identities[idx].clone());
    }

    /// Return all node indices in the subtree rooted at `(origin, pid)` (inclusive).
    pub fn subtree_indices(&self, origin: &ProcessOrigin, root_pid: u32) -> Vec<usize> {
        let Some(root_idx) = self.index_of(origin, root_pid) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut visited = HashSet::new();
        self.collect_preorder_indices(root_idx, &mut visited, &mut out);
        out
    }

    fn collect_preorder_indices(
        &self,
        idx: usize,
        visited: &mut HashSet<usize>,
        out: &mut Vec<usize>,
    ) {
        if !visited.insert(idx) {
            return;
        }
        out.push(idx);
        for &child in &self.children[idx] {
            self.collect_preorder_indices(child, visited, out);
        }
    }

    /// Total memory (bytes) across a process and all its descendants (O(1) cached lookup).
    pub fn subtree_memory_bytes(
        &self,
        _processes: &[ProcessInfo],
        origin: &ProcessOrigin,
        root_pid: u32,
    ) -> u64 {
        self.index_of(origin, root_pid)
            .map_or(0, |i| self.subtree_memory_by_index(i))
    }

    /// Total CPU percentage across a process and all its descendants (O(1) cached lookup).
    pub fn subtree_cpu_percent(
        &self,
        _processes: &[ProcessInfo],
        origin: &ProcessOrigin,
        root_pid: u32,
    ) -> f32 {
        self.index_of(origin, root_pid)
            .and_then(|i| self.subtree_cpu.get(i).copied())
            .unwrap_or(0.0)
    }

    /// Flatten the entire forest into pre-order [`TreeRow`] entries for UI tree views in O(n).
    pub fn flatten_with_depth(&self) -> Vec<TreeRow> {
        let mut rows = Vec::with_capacity(self.identities.len());
        let mut visited = HashSet::new();
        for &root in &self.roots {
            self.flatten_node(root, 0, &mut visited, &mut rows);
        }
        rows
    }

    fn flatten_node(
        &self,
        idx: usize,
        depth: usize,
        visited: &mut HashSet<usize>,
        rows: &mut Vec<TreeRow>,
    ) {
        if !visited.insert(idx) {
            return;
        }
        rows.push(TreeRow {
            index: idx,
            depth,
            has_children: !self.children[idx].is_empty(),
            descendant_count: self.descendant_counts[idx],
        });
        for &child in &self.children[idx] {
            self.flatten_node(child, depth + 1, visited, rows);
        }
    }
}

/// Guard against PID reuse when inferring parent-child links:
/// if both creation timestamps are known, a true parent must have started on or before
/// its child (allowing a small OS jitter window).
fn parent_started_before_child(parent: &ProcessInfo, child: &ProcessInfo) -> bool {
    if let (Some(p_ms), Some(c_ms)) = (parent.created_at_ms, child.created_at_ms) {
        if p_ms > c_ms.saturating_add(PARENT_START_JITTER_MS) {
            return false;
        }
    } else if parent.start_time_ticks > 0 && child.start_time_ticks > 0 {
        // Fallback: if exact raw ticks are available and parent is strictly newer, reject.
        if parent.start_time_ticks > child.start_time_ticks {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DevContext, TrustStatus};

    fn proc_node(
        pid: u32,
        ppid: u32,
        origin: ProcessOrigin,
        created_at_ms: u64,
        mem: u64,
    ) -> ProcessInfo {
        ProcessInfo {
            pid,
            ppid,
            origin,
            name: format!("p{pid}"),
            exe_path: None,
            cmdline: None,
            cwd: None,
            cpu_percent: 1.5,
            memory_bytes: mem,
            private_bytes: None,
            thread_count: 1,
            handle_count: None,
            session_id: None,
            start_time_ticks: created_at_ms * 10_000,
            created_at_ms: Some(created_at_ms),
            user: None,
            trust: TrustStatus::Unknown,
            signer: None,
            description: None,
            is_wow64: false,
            access_denied: false,
            is_system: false,
            ports: vec![],
            dev: DevContext::default(),
        }
    }

    #[test]
    fn builds_hierarchy_and_returns_bottom_up_kill_order() {
        let procs = vec![
            proc_node(100, 1, ProcessOrigin::Windows, 10_000, 100),
            proc_node(200, 100, ProcessOrigin::Windows, 12_000, 200),
            proc_node(300, 200, ProcessOrigin::Windows, 14_000, 300),
            proc_node(201, 100, ProcessOrigin::Windows, 15_000, 50),
        ];

        let tree = ProcessTree::build(&procs);
        assert_eq!(tree.roots(), &[0]);

        let order = tree.descendants_postorder(&ProcessOrigin::Windows, 100);
        let pids: Vec<u32> = order.iter().map(|i| i.pid).collect();
        // Leaf 300 must come before parent 200; both 200 & 201 must come before root 100.
        assert_eq!(pids.last(), Some(&100));
        let pos_300 = pids.iter().position(|&p| p == 300).unwrap();
        let pos_200 = pids.iter().position(|&p| p == 200).unwrap();
        assert!(pos_300 < pos_200);
        assert_eq!(
            tree.subtree_memory_bytes(&procs, &ProcessOrigin::Windows, 100),
            650
        );

        let flat = tree.flatten_with_depth();
        assert_eq!(flat.len(), 4);
        assert_eq!(flat[0].depth, 0);
        assert_eq!(flat[0].descendant_count, 3);
    }

    #[test]
    fn rejects_pid_reused_parent_that_started_after_child() {
        // Parent PID 10 was reused at t=50_000, long after child PID 20 started at t=10_000.
        let procs = vec![
            proc_node(10, 1, ProcessOrigin::Windows, 50_000, 100),
            proc_node(20, 10, ProcessOrigin::Windows, 10_000, 100),
        ];
        let tree = ProcessTree::build(&procs);
        assert_eq!(tree.roots().len(), 2);
        assert_eq!(
            tree.descendants_postorder(&ProcessOrigin::Windows, 10)
                .len(),
            1
        );
    }

    #[test]
    fn isolates_windows_and_wsl_pid_namespaces() {
        let procs = vec![
            proc_node(42, 1, ProcessOrigin::Windows, 10_000, 100),
            proc_node(99, 42, ProcessOrigin::Wsl("Ubuntu".into()), 12_000, 100),
        ];
        let tree = ProcessTree::build(&procs);
        // WSL PID 99 with ppid=42 must NOT attach to Windows PID 42.
        assert_eq!(tree.roots().len(), 2);
    }

    #[test]
    fn breaks_cycles_cleanly() {
        let procs = vec![
            proc_node(10, 20, ProcessOrigin::Windows, 10_000, 100),
            proc_node(20, 10, ProcessOrigin::Windows, 10_000, 100),
        ];
        let tree = ProcessTree::build(&procs);
        let flat = tree.flatten_with_depth();
        assert_eq!(flat.len(), 2);
    }

    #[test]
    fn breaks_cycle_without_detaching_non_cycle_descendant() {
        // C(30) -> A(10) -> B(20) -> A(10): C is NOT part of the cycle and must stay child of A.
        let procs = vec![
            proc_node(30, 10, ProcessOrigin::Windows, 10_000, 100),
            proc_node(10, 20, ProcessOrigin::Windows, 10_000, 200),
            proc_node(20, 10, ProcessOrigin::Windows, 10_000, 300),
        ];
        let tree = ProcessTree::build(&procs);
        let c_idx = tree.index_of(&ProcessOrigin::Windows, 30).unwrap();
        let a_idx = tree.index_of(&ProcessOrigin::Windows, 10).unwrap();
        assert_eq!(tree.parent_index(c_idx), Some(a_idx));
        assert_eq!(tree.roots().len(), 1);
        assert_eq!(tree.flatten_with_depth().len(), 3);
        assert_eq!(tree.subtree_memory_by_index(tree.roots()[0]), 600);
        assert_eq!(tree.descendant_count_by_index(tree.roots()[0]), 2);
    }

    #[test]
    fn build_refs_precomputes_cached_counts_memory_and_cpu() {
        let procs = vec![
            proc_node(10, 1, ProcessOrigin::Windows, 10_000, 100),
            proc_node(20, 10, ProcessOrigin::Windows, 11_000, 250),
        ];
        let refs: Vec<&ProcessInfo> = procs.iter().collect();
        let tree = ProcessTree::build_refs(&refs);
        assert_eq!(tree.descendant_count(&ProcessOrigin::Windows, 10), 1);
        assert_eq!(tree.descendant_count(&ProcessOrigin::Windows, 20), 0);
        assert_eq!(
            tree.subtree_memory_bytes(&procs, &ProcessOrigin::Windows, 10),
            350
        );
        assert!(
            (tree.subtree_cpu_percent(&procs, &ProcessOrigin::Windows, 10) - 3.0).abs() < 1e-4
        );
    }
}
