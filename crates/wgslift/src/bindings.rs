//! Where the WGSL binds each resource.

use std::collections::{HashMap, HashSet};
use std::fmt;

use wgslift_syntax::Diagnostic;

use crate::ir::{Global, UniformBlock};
use crate::reflection::{Binding, BindingKind, Register};

/// How the resources get their `@group` and `@binding`. Two resources in one place are
/// an error.
#[derive(Default)]
#[non_exhaustive]
pub enum Bindings<'a> {
    /// The numbers 0, 1, 2 and so on, in the group `Options::group`. They change when the
    /// shader uses another resource.
    #[default]
    Packed,
    /// The places that the source names, so all stages and variants of a shader agree.
    /// `register(t3, space1)` is binding 3 plus `RegisterShifts::t` in group 1. Without a
    /// `register`, `[[vk::binding(3, 1)]]` is binding 3 in group 1. A resource without
    /// both takes the first free register, as in dxc. The counter of a buffer follows the
    /// buffer, see `RegisterShifts::counter`. `Options::group` is added to each group.
    Registers(RegisterShifts),
    /// The group and the binding that a function gives for each resource. It gets the
    /// binding with the numbers of `Packed`.
    Custom(&'a mut dyn FnMut(&Binding) -> (u32, u32)),
}

impl fmt::Debug for Bindings<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Bindings::Packed => f.write_str("Packed"),
            Bindings::Registers(shifts) => f.debug_tuple("Registers").field(shifts).finish(),
            Bindings::Custom(_) => f.write_str("Custom"),
        }
    }
}

/// What to add to the number of a register, because the four classes of registers share
/// the numbers of a bind group. The defaults leave room for every register of
/// Direct3D 11.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RegisterShifts {
    /// For constant buffers: 0.
    pub b: u32,
    /// For textures and read-only buffers: 100.
    pub t: u32,
    /// For samplers: 300.
    pub s: u32,
    /// For writable textures and buffers: 400.
    pub u: u32,
    /// For the counters of writable buffers: 500. A counter has the group and the number
    /// of its buffer. Direct3D gives it no register.
    pub counter: u32,
}

impl Default for RegisterShifts {
    fn default() -> Self {
        RegisterShifts {
            b: 0,
            t: 100,
            s: 300,
            u: 400,
            counter: 500,
        }
    }
}

impl RegisterShifts {
    fn of(&self, class: char) -> Option<u32> {
        match class {
            'b' => Some(self.b),
            't' => Some(self.t),
            's' => Some(self.s),
            'u' => Some(self.u),
            _ => None,
        }
    }
}

/// Moves the packed `bindings` of `globals` to the places that `policy` gives.
pub(crate) fn assign(
    globals: &mut [Global],
    bindings: &mut [Binding],
    group: u32,
    policy: Bindings<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    let mut bound: Vec<&mut Global> = globals.iter_mut().filter(|g| g.binding.is_some()).collect();
    bound.sort_by_key(|g| g.binding);
    let places: Vec<Option<(u32, u32)>> = match policy {
        Bindings::Packed => return,
        Bindings::Custom(choose) => bindings.iter().map(|b| Some(choose(b))).collect(),
        Bindings::Registers(shifts) => registers(&bound, bindings, group, shifts),
    };
    let mut owners: HashMap<(u32, u32), usize> = HashMap::new();
    for (i, place) in places.into_iter().enumerate() {
        let Some((group, binding)) = place else {
            let message = format!("the register of `{}` is too large", bindings[i].name);
            diagnostics.push(Diagnostic::error(bound[i].span, message));
            continue;
        };
        if let Some(other) = owners.insert((group, binding), i) {
            let what = |b: &Binding| match b.kind {
                BindingKind::Counter => format!("the counter of `{}`", b.name),
                _ => format!("`{}`", b.name),
            };
            let (a, b) = (what(&bindings[other]), what(&bindings[i]));
            let message = format!("{a} and {b} are both @group({group}) @binding({binding})");
            diagnostics.push(Diagnostic::error(bound[i].span, message));
        }
        bound[i].binding = Some((group, binding));
        (bindings[i].group, bindings[i].binding) = (group, binding);
    }
    bindings.sort_by_key(|b| (b.group, b.binding));
}

/// The place of each binding for `Bindings::Registers`.
fn registers(
    globals: &[&mut Global],
    bindings: &[Binding],
    group: u32,
    shifts: RegisterShifts,
) -> Vec<Option<(u32, u32)>> {
    let place = |r: Register| {
        let binding = r.index.checked_add(shifts.of(r.class)?)?;
        Some((r.space.checked_add(group)?, binding))
    };
    let mut places: Vec<Option<(u32, u32)>> = vec![None; bindings.len()];
    let mut taken = HashSet::new();
    let (mut counters, mut automatic) = (Vec::new(), Vec::new());
    for (i, (global, binding)) in globals.iter().zip(bindings).enumerate() {
        let (index, len) = global.element.as_ref().map_or((0, 1), |e| (e.index, e.len));
        match (binding.register, global.vulkan) {
            (Some(register), _) => {
                let class = class(global, binding);
                places[i] = place(Register { class, ..register });
            }
            (None, Some((set, first))) => {
                places[i] = set.checked_add(group).zip(first.checked_add(index));
            }
            (None, None) if binding.kind == BindingKind::Counter => counters.push(i),
            (None, None) => automatic.push(i),
        }
        // All elements of an array take a register, also when the shader uses only one.
        if let Some((group, binding)) = places[i] {
            let first = binding - index;
            taken.extend((first..first.saturating_add(len)).map(|b| (group, b)));
        }
    }
    automatic.sort_by_key(|&i| bindings[i].name != UniformBlock::GLOBALS);
    let mut arrays: HashMap<usize, u32> = HashMap::new();
    for i in automatic {
        let register = |index: u32| {
            place(Register {
                class: class(globals[i], &bindings[i]),
                index,
                space: globals[i].automatic.space,
            })
        };
        let mut first_free = |len: u32| {
            let mut start = 0;
            let used = |index: &u32| register(*index).is_some_and(|p| taken.contains(&p));
            while let Some(last) = (start..start + len).rev().find(used) {
                start = last + 1;
            }
            taken.extend((start..start + len).filter_map(register));
            start
        };
        places[i] = register(match &globals[i].element {
            Some(e) => *arrays.entry(e.array).or_insert_with(|| first_free(e.len)) + e.index,
            None => first_free(1),
        });
    }
    // A counter comes directly after its buffer.
    for i in counters {
        let buffer = i - 1;
        let has_register = bindings[buffer].register.is_some() || globals[buffer].vulkan.is_none();
        let shift = if has_register { shifts.u } else { 0 };
        places[i] = places[buffer].and_then(|(group, binding)| {
            Some((group, (binding - shift).checked_add(shifts.counter)?))
        });
    }
    places
}

/// The register class of a resource. The texture of a Direct3D 9 sampler is in `t`.
fn class(global: &Global, binding: &Binding) -> char {
    match &binding.kind {
        BindingKind::UniformBuffer { .. } if global.automatic.texture_buffer => 't',
        BindingKind::UniformBuffer { .. } => 'b',
        BindingKind::Sampler { .. } => 's',
        BindingKind::StorageBuffer { writable: true, .. }
        | BindingKind::StorageTexture { .. }
        | BindingKind::Counter => 'u',
        BindingKind::Texture { .. } | BindingKind::StorageBuffer { .. } => 't',
    }
}
