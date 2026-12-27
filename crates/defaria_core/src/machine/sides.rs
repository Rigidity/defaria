//! Per-machine changes to the ports a mod declares. A setting borrows an
//! existing port, including its slot group, tank and filter. A storage
//! port can also be restricted to either direction.

use crate::{
    block_entity::{BlockEntityPart, Value},
    content::{BlockState, Content, Direction, Machine, MachinePort, PortRole, Solver},
};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

/// In machine-local coordinates, so a setting turns with the block.
/// No source closes the face. The source is always a *declared* port,
/// even if its own side has been closed.
#[derive(Reflect, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Side {
    pub kind: usize,
    pub face: Direction,
    pub source: Option<(Direction, PortRole)>,
}

#[derive(Component, Reflect, Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[reflect(Component)]
pub struct Sides(Vec<Side>);

impl Machine {
    pub fn local_face(&self, face: Direction) -> Direction {
        Direction::ALL
            .into_iter()
            .find(|&side| self.sides[side as usize] == face)
            .unwrap()
    }

    /// The editable network kinds, in definition order.
    pub fn side_kinds(&self) -> impl Iterator<Item = usize> + '_ {
        self.ports.iter().enumerate().filter_map(|(i, p)| {
            ((p.slots.is_some() || p.tank.is_some())
                && !self.ports[..i]
                    .iter()
                    .any(|other| other.network == p.network))
            .then_some(p.network)
        })
    }

    /// The stable source of a port on a world face, for scripts.
    pub fn source(&self, kind: usize, face: Direction) -> Option<Direction> {
        let i = self
            .ports
            .iter()
            .position(|p| p.network == kind && p.face == face)?;
        Some(self.sources[i])
    }

    /// The original port a setting copies, even after the machine turns.
    pub fn declared(&self, kind: usize, source: Direction) -> Option<&MachinePort> {
        self.ports
            .iter()
            .zip(&self.sources)
            .find_map(|(p, &s)| (s == source && p.network == kind).then_some(p))
    }

    /// Available routes, collapsing identical ports on several faces.
    pub fn routes(&self, kind: usize) -> Vec<(Direction, PortRole)> {
        let mut routes = Vec::new();
        for (p, &source) in self
            .ports
            .iter()
            .zip(&self.sources)
            .filter(|(p, _)| p.network == kind && (p.slots.is_some() || p.tank.is_some()))
        {
            for role in [PortRole::Input, PortRole::Output, PortRole::Store] {
                if p.role != role && p.role != PortRole::Store {
                    continue;
                }
                let route = (source, role);
                if !routes
                    .iter()
                    .any(|&old| self.route(kind, p.face, old) == self.route(kind, p.face, route))
                {
                    routes.push(route);
                }
            }
        }
        routes
    }

    pub fn route(
        &self,
        kind: usize,
        face: Direction,
        (source, role): (Direction, PortRole),
    ) -> Option<MachinePort> {
        let p = self.declared(kind, source)?;
        (role.fits(Solver::Item)
            && (p.role == role || p.role == PortRole::Store)
            && (p.slots.is_some() || p.tank.is_some()))
        .then_some(MachinePort { face, role, ..*p })
    }
}

impl Sides {
    pub fn customizes(&self, kind: usize) -> bool {
        self.0.iter().any(|side| side.kind == kind)
    }

    fn setting(&self, machine: &Machine, kind: usize, face: Direction) -> Option<&Side> {
        self.0
            .iter()
            .find(|s| s.kind == kind && machine.sides[s.face as usize] == face)
    }

    /// The world face a script can pass back to set_port to copy this route.
    pub fn original_face(&self, machine: &Machine, port: &MachinePort) -> Direction {
        self.setting(machine, port.network, port.face)
            .and_then(|side| side.source)
            .and_then(|(source, _)| machine.declared(port.network, source))
            .map_or(port.face, |declared| declared.face)
    }

    /// Effective port on a world face, including untouched defaults.
    pub fn port(&self, machine: &Machine, kind: usize, face: Direction) -> Option<MachinePort> {
        if let Some(change) = self.setting(machine, kind, face) {
            return machine.route(kind, face, change.source?);
        }
        machine.port(kind, face).copied()
    }

    pub fn ports(&self, machine: &Machine) -> Vec<MachinePort> {
        let mut ports = machine.ports.clone();
        for change in &self.0 {
            let face = machine.sides[change.face as usize];
            ports.retain(|p| p.network != change.kind || p.face != face);
            if let Some(port) = self.port(machine, change.kind, face) {
                ports.push(port);
            }
        }
        ports
    }

    /// Reject arbitrary network, slot, tank or filter choices from
    /// clients, scripts and saves.
    fn valid(machine: &Machine, change: Side) -> bool {
        machine.side_kinds().any(|k| k == change.kind)
            && change.source.is_none_or(|route| {
                machine
                    .route(change.kind, machine.sides[change.face as usize], route)
                    .is_some()
            })
    }

    pub fn set(&mut self, machine: &Machine, change: Side) -> bool {
        if !Self::valid(machine, change) {
            return false;
        }
        let Side { kind, face, source } = change;
        let world = machine.sides[face as usize];
        let port = source.and_then(|route| machine.route(kind, world, route));
        if self.port(machine, kind, world) == port {
            return false;
        }
        self.0.retain(|s| s.kind != kind || s.face != face);
        if port.as_ref() != machine.port(kind, world) {
            self.0.push(change);
        }
        true
    }
}

impl BlockEntityPart for Sides {
    const KEY: &'static str = "sides";

    fn new(state: BlockState, content: &Content) -> Option<Self> {
        content
            .machine(state)?
            .side_kinds()
            .next()
            .map(|_| Self::default())
    }

    fn save(&self, content: &Content) -> Value {
        Value::List(
            self.0
                .iter()
                .map(|s| {
                    let mut fields = std::collections::BTreeMap::from([
                        (
                            "kind".into(),
                            Value::Text(content.networks[s.kind].id.clone()),
                        ),
                        ("face".into(), Value::Text(s.face.name().into())),
                    ]);
                    if let Some((source, role)) = s.source {
                        fields.insert("source".into(), Value::Text(source.name().into()));
                        fields.insert("role".into(), Value::Text(role.name().into()));
                    }
                    Value::Table(fields)
                })
                .collect(),
        )
    }

    fn load(value: &Value, version: u32, state: BlockState, content: &Content) -> Option<Self> {
        let (1, Value::List(list)) = (version, value) else {
            return None;
        };
        let machine = content.machine(state)?;
        let mut sides = Self::new(state, content)?;
        for entry in list {
            let t = entry.as_table()?;
            let text = |key| match t.get(key) {
                Some(Value::Text(s)) => Some(s.as_str()),
                _ => None,
            };
            let Some(kind) = content.network(text("kind")?) else {
                continue;
            };
            let face = Direction::from_name(text("face")?)?;
            let source = if t.contains_key("source") || t.contains_key("role") {
                let role = text("role")?;
                let role = [PortRole::Input, PortRole::Output, PortRole::Store]
                    .into_iter()
                    .find(|r| r.name() == role)?;
                Some((Direction::from_name(text("source")?)?, role))
            } else {
                None
            };
            // Even an override equal to today's default can matter after
            // turning: a fixed port need not turn with the machine's front.
            let change = Side { kind, face, source };
            if Self::valid(machine, change) {
                sides.0.retain(|s| s.kind != kind || s.face != face);
                sides.0.push(change);
            }
        }
        Some(sides)
    }
}
