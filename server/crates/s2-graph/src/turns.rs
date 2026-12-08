//! Tracing models on several threads with the result of tracing them one after the
//! other in dependency order: each model sees the relations as they would stand at its
//! turn, whatever has been traced meanwhile.

use std::any::Any;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, PoisonError};

use s2_catalog::{Catalog, RelationKey, RelationSchema, SchemaChange, SchemaLookup};
use s2_lineage::InjectedModel;
use s2_project::{NodeId, NodeKind, ProjectNode, ProjectSnapshot};

use crate::NodeLineage;
use crate::build::{
    apply_warehouse_types, differs_for_readers, differs_in_columns, fold_key,
    prepare_declared_lineage, prepare_fallback_schema, prepare_model_schema,
    prepare_summary, reads_own_relation, trace_model,
};

pub(crate) const MAX_THREADS: usize = 8;
pub(crate) const THREAD_STACK_BYTES: usize = s2_sql::WORK_STACK_BYTES;
const NO_WRITER: usize = usize::MAX;

/// A node traced in its turn.
pub(crate) struct Traced {
    pub lineage: NodeLineage,
    /// For a model: the schema it leaves in the catalog.
    pub registered: Option<RelationSchema>,
    /// Its children must be traced again.
    pub dirties_children: bool,
}

/// What a settled model left in the catalog; `None` when it left it as it was.
type Registration = Option<(RelationKey, RelationSchema)>;

/// What every turn reads: the project, the catalog before any turn, and the turns
/// settled so far.
struct Turns<'a> {
    order: &'a [NodeId],
    snapshot: &'a ProjectSnapshot,
    catalog: &'a Catalog,
    injected: &'a [InjectedModel],
    previous: &'a BTreeMap<NodeId, NodeLineage>,
    changed: &'a HashSet<NodeId>,
    /// Folded relation key to the position of the model that writes it.
    writers: HashMap<RelationKey, usize>,
    /// By position, set once the node has had its turn.
    settled: Vec<OnceLock<Registration>>,
    /// By position: the positions of the parents that come before it.
    parents: Vec<Vec<usize>>,
}

/// Which nodes can have their turn now, shared by the tracing threads.
struct Schedule {
    unsettled_parents: Vec<usize>,
    children: Vec<Vec<usize>>,
    /// Earliest position first.
    ready: BinaryHeap<Reverse<usize>>,
    /// By the position of the writer they read too early.
    waiting: HashMap<usize, Vec<usize>>,
    outcomes: Vec<Option<Traced>>,
    unsettled: usize,
    panic: Option<Box<dyn Any + Send>>,
}

/// Per position in `order`: the trace of each node that had to be traced, as a
/// sequential pass that traces `changed` and the children of what changed would.
/// `None` when relations are written by more than one node, or under more than one
/// spelling: the turns are then not independent of the tracing order.
pub(crate) fn trace_in_turns(
    order: &[NodeId],
    snapshot: &ProjectSnapshot,
    catalog: &Catalog,
    injected: &[InjectedModel],
    previous: &BTreeMap<NodeId, NodeLineage>,
    changed: &HashSet<NodeId>,
) -> Option<Vec<Option<Traced>>> {
    let turns = Turns {
        order,
        snapshot,
        catalog,
        injected,
        previous,
        changed,
        writers: gather_single_writers(order, snapshot, catalog)?,
        settled: order.iter().map(|_| OnceLock::new()).collect(),
        parents: gather_earlier_parents(order, snapshot),
    };
    let schedule = Mutex::new(Schedule::new(&turns.parents));
    let wake = Condvar::new();
    std::thread::scope(|scope| {
        let mut started = 0;
        for _ in 0..order.len().clamp(1, MAX_THREADS) {
            let spawned = std::thread::Builder::new()
                .stack_size(THREAD_STACK_BYTES)
                .spawn_scoped(scope, || turns.take_turns(&schedule, &wake));
            if spawned.is_ok() {
                started += 1;
            }
        }
        // When no thread can start, the calling thread takes every turn itself.
        if started == 0 {
            turns.take_turns(&schedule, &wake);
        }
    });
    let schedule = schedule
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some(panic) = schedule.panic {
        resume_unwind(panic);
    }
    Some(schedule.outcomes)
}

impl Schedule {
    fn new(parents: &[Vec<usize>]) -> Schedule {
        let mut children = vec![Vec::new(); parents.len()];
        for (position, earlier) in parents.iter().enumerate() {
            for &parent in earlier {
                children[parent].push(position);
            }
        }
        let ready = (0..parents.len())
            .filter(|&position| parents[position].is_empty())
            .map(Reverse)
            .collect();
        Schedule {
            unsettled_parents: parents.iter().map(Vec::len).collect(),
            children,
            ready,
            waiting: HashMap::new(),
            outcomes: parents.iter().map(|_| None).collect(),
            unsettled: parents.len(),
            panic: None,
        }
    }

    fn settle(&mut self, turns: &Turns, position: usize, traced: Option<Traced>) {
        let registration = traced.as_ref().and_then(|traced| {
            let key = turns.snapshot.nodes[&turns.order[position]]
                .relation
                .clone();
            Some((key, traced.registered.clone()?))
        });
        let _ = turns.settled[position].set(registration);
        self.outcomes[position] = traced;
        self.unsettled -= 1;
        for &child in &self.children[position] {
            self.unsettled_parents[child] -= 1;
            if self.unsettled_parents[child] == 0 {
                self.ready.push(Reverse(child));
            }
        }
        let waiters = self.waiting.remove(&position).unwrap_or_default();
        self.ready.extend(waiters.into_iter().map(Reverse));
    }
}

/// Every model or snapshot writes a relation no other node writes or declares, and
/// that the catalog holds under that spelling only, if at all.
fn gather_single_writers(
    order: &[NodeId],
    snapshot: &ProjectSnapshot,
    catalog: &Catalog,
) -> Option<HashMap<RelationKey, usize>> {
    let mut spellings: HashMap<RelationKey, Vec<&RelationKey>> = HashMap::new();
    for (key, _) in catalog.relations() {
        spellings.entry(fold_key(key)).or_default().push(key);
    }
    let mut writers = HashMap::new();
    let mut declared = HashSet::new();
    for (position, id) in order.iter().enumerate() {
        let node = &snapshot.nodes[id];
        let folded = fold_key(&node.relation);
        if matches!(node.kind, NodeKind::Source | NodeKind::Seed) {
            declared.insert(folded);
            continue;
        }
        let stored = spellings
            .get(&folded)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let stored_as_written = stored.iter().all(|key| **key == node.relation);
        if stored.len() > 1 || !stored_as_written {
            return None;
        }
        if writers.insert(folded, position).is_some() {
            return None;
        }
    }
    match declared.iter().any(|folded| writers.contains_key(folded)) {
        true => None,
        false => Some(writers),
    }
}

/// By position: the positions of the parents that come before it.
fn gather_earlier_parents(
    order: &[NodeId],
    snapshot: &ProjectSnapshot,
) -> Vec<Vec<usize>> {
    let positions: HashMap<&NodeId, usize> =
        order.iter().enumerate().map(|(at, id)| (id, at)).collect();
    order
        .iter()
        .enumerate()
        .map(|(at, id)| {
            snapshot.nodes[id]
                .depends_on
                .iter()
                .filter(|parent| *parent != id)
                .filter_map(|parent| positions.get(parent).copied())
                .filter(|&parent| parent < at)
                .collect()
        })
        .collect()
}

impl Turns<'_> {
    /// Each thread takes the earliest ready node until every node is settled. The
    /// first unsettled node is always ready or being traced, so this ends.
    fn take_turns(&self, schedule: &Mutex<Schedule>, wake: &Condvar) {
        loop {
            let mut shared = lock(schedule);
            let position = loop {
                if shared.unsettled == 0 || shared.panic.is_some() {
                    return;
                }
                if let Some(Reverse(position)) = shared.ready.pop() {
                    break position;
                }
                shared = wake.wait(shared).unwrap_or_else(PoisonError::into_inner);
            };
            let wanted = self.is_wanted(position, &shared);
            drop(shared);
            let turn =
                catch_unwind(AssertUnwindSafe(|| self.take_turn(position, wanted)));
            let mut shared = lock(schedule);
            match turn {
                Ok(Ok(traced)) => shared.settle(self, position, traced),
                Ok(Err(writer)) if self.settled[writer].get().is_some() => {
                    shared.ready.push(Reverse(position))
                }
                Ok(Err(writer)) => {
                    shared.waiting.entry(writer).or_default().push(position)
                }
                Err(panic) => shared.panic = Some(panic),
            }
            wake.notify_all();
        }
    }

    /// As one pass in order decides it: changed, new, or a child of a node whose
    /// schema changed.
    fn is_wanted(&self, position: usize, schedule: &Schedule) -> bool {
        let id = &self.order[position];
        let dirtied = self.parents[position].iter().any(|&parent| {
            schedule.outcomes[parent]
                .as_ref()
                .is_some_and(|traced| traced.dirties_children)
        });
        dirtied || self.changed.contains(id) || !self.previous.contains_key(id)
    }

    /// `Err` names the writer of a relation the model read before that writer's turn.
    fn take_turn(
        &self,
        position: usize,
        wanted: bool,
    ) -> Result<Option<Traced>, usize> {
        let node = &self.snapshot.nodes[&self.order[position]];
        match (wanted, node.kind) {
            (false, _) => Ok(None),
            (true, NodeKind::Source | NodeKind::Seed) => {
                Ok(Some(self.trace_declared(node)))
            }
            (true, NodeKind::Model | NodeKind::Snapshot) => {
                self.trace_model_in_turn(position, node).map(Some)
            }
        }
    }

    fn trace_declared(&self, node: &ProjectNode) -> Traced {
        let lineage = prepare_declared_lineage(
            prepare_summary(node),
            self.catalog,
            &node.relation,
        );
        Traced {
            dirties_children: self.differs_from_previous(&lineage),
            lineage,
            registered: None,
        }
    }

    /// As `trace_and_register_model` would, at its turn; `Err` names the writer of a
    /// relation it read before that writer's turn.
    fn trace_model_in_turn(
        &self,
        position: usize,
        node: &ProjectNode,
    ) -> Result<Traced, usize> {
        let summary = prepare_summary(node);
        let before = self.catalog.find_relation(&node.relation);
        let fallback = before.is_none().then(|| prepare_fallback_schema(node));
        let view = self.view(position, node, fallback.clone());
        let mut lineage =
            trace_model(node, summary.clone(), self.snapshot, &view, self.injected);
        view.check_turn()?;
        apply_warehouse_types(&mut lineage, self.catalog, &node.relation);
        let mut registered = prepare_model_schema(node, &lineage);
        let seen = fallback
            .as_ref()
            .or(before.map(|(_, schema)| schema))
            .expect("the catalog's schema, or a fallback where it has none");
        let change = match seen.differs_in_shape(&registered) {
            true => SchemaChange::Changed,
            false => SchemaChange::Unchanged,
        };
        if differs_in_columns(seen, &registered) && reads_own_relation(&lineage) {
            let view = self.view(position, node, Some(registered.clone()));
            lineage = trace_model(node, summary, self.snapshot, &view, self.injected);
            view.check_turn()?;
            apply_warehouse_types(&mut lineage, self.catalog, &node.relation);
            registered = prepare_model_schema(node, &lineage);
        }
        let change = match before {
            None => SchemaChange::Created,
            Some(_) => change,
        };
        Ok(Traced {
            dirties_children: self.differs_from_previous(&lineage)
                || change == SchemaChange::Changed,
            lineage,
            registered: Some(registered),
        })
    }

    fn view<'v>(
        &'v self,
        position: usize,
        node: &'v ProjectNode,
        own: Option<RelationSchema>,
    ) -> TurnView<'v> {
        TurnView {
            turns: self,
            position,
            own: own.map(|schema| (node.relation.clone(), schema)),
            read_too_early: AtomicUsize::new(NO_WRITER),
        }
    }

    fn differs_from_previous(&self, lineage: &NodeLineage) -> bool {
        match self.previous.get(&lineage.summary.id) {
            Some(previous) => differs_for_readers(previous, lineage),
            None => true,
        }
    }
}

fn lock(schedule: &Mutex<Schedule>) -> MutexGuard<'_, Schedule> {
    schedule.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The catalog as one model sees it at its turn: what models before it registered,
/// itself as it stands, and the rest as it was before any turn.
struct TurnView<'a> {
    turns: &'a Turns<'a>,
    position: usize,
    own: Option<(RelationKey, RelationSchema)>,
    /// The position of a writer read before its turn, else `NO_WRITER`.
    read_too_early: AtomicUsize,
}

impl TurnView<'_> {
    fn check_turn(&self) -> Result<(), usize> {
        match self.read_too_early.load(Ordering::Relaxed) {
            NO_WRITER => Ok(()),
            writer => Err(writer),
        }
    }
}

impl SchemaLookup for TurnView<'_> {
    fn find_relation(
        &self,
        key: &RelationKey,
    ) -> Option<(&RelationKey, &RelationSchema)> {
        let as_before = || self.turns.catalog.find_relation(key);
        let Some(&writer) = self.turns.writers.get(&fold_key(key)) else {
            return as_before();
        };
        if writer == self.position {
            return match &self.own {
                Some((own_key, schema)) => Some((own_key, schema)),
                None => as_before(),
            };
        }
        if writer > self.position {
            return as_before();
        }
        match self.turns.settled[writer].get() {
            Some(Some((writer_key, schema))) => Some((writer_key, schema)),
            Some(None) => as_before(),
            None => {
                self.read_too_early.store(writer, Ordering::Relaxed);
                as_before()
            }
        }
    }
}
