//! The WebGPU features and limits that a module needs.

use crate::Stage;
use crate::interface::{Builtin, Slot};
use crate::ir::{Block, Expr, ExprKind, Function, Module, Root, Space};
use crate::reflection::{
    Binding, BindingKind, Feature, IoBinding, RequiredLimit, StorageAccess, TextureFormat,
};
use crate::sema::visit_block;
use crate::types::Type;

/// The features that `module` needs, each one once.
pub(crate) fn features(module: &Module, bindings: &[Binding]) -> Vec<Feature> {
    let mut features = Vec::new();
    let mut add = |feature: Feature| {
        if !features.contains(&feature) {
            features.push(feature);
        }
    };
    let subgroup = |g: &crate::ir::Global| {
        matches!(
            g.builtin,
            Some(Builtin::SubgroupSize | Builtin::SubgroupInvocationId)
        )
    };
    if module.globals.iter().any(subgroup) || module.functions.iter().any(|f| calls_wave(&f.body)) {
        add(Feature::Subgroups);
    }
    let interface = &module.interface;
    let params = interface.params.iter();
    let trees = params.flat_map(|(input, output)| input.iter().chain(output));
    for tree in trees.chain(&interface.ret) {
        tree.leaves(&mut |leaf| match leaf.slot {
            Slot::Builtin(Builtin::PrimitiveIndex) => add(Feature::PrimitiveIndex),
            Slot::ClipDistances(_) => add(Feature::ClipDistances),
            _ => {}
        });
    }
    for binding in bindings {
        if let BindingKind::StorageTexture { format, access, .. } = &binding.kind {
            storage_feature(*format, *access)
                .into_iter()
                .for_each(&mut add);
        }
    }
    features
}

fn calls_wave(body: &Block) -> bool {
    let mut found = false;
    let mut look = |e: &Expr| {
        if let ExprKind::Builtin(name, _) = &e.kind {
            found |= name.starts_with("subgroup") || name.starts_with("quad");
        }
    };
    visit_block(body, &mut look, &mut |_| {});
    found
}

/// What a storage texture needs besides the core of WebGPU.
pub(crate) fn storage_feature(format: TextureFormat, access: StorageAccess) -> Option<Feature> {
    use TextureFormat as F;
    match format {
        F::R32Float | F::R32Sint | F::R32Uint => None,
        _ if access == StorageAccess::ReadWrite => Some(Feature::TextureFormatsTier2),
        F::Rgba32Uint | F::Rgba32Sint | F::Rgba32Float => None,
        F::Rgba16Uint | F::Rgba16Sint | F::Rgba16Float => None,
        F::Rgba8Unorm | F::Rgba8Snorm | F::Rgba8Uint | F::Rgba8Sint => None,
        F::Rg32Uint | F::Rg32Sint | F::Rg32Float => None,
        F::Bgra8Unorm => Some(Feature::Bgra8UnormStorage),
        _ => Some(Feature::TextureFormatsTier1),
    }
}

/// The limits that `module` needs above the defaults of WebGPU.
pub(crate) fn limits(
    module: &Module,
    stage: Stage,
    bindings: &[Binding],
    inputs: &[IoBinding],
    outputs: &[IoBinding],
) -> Vec<RequiredLimit> {
    let count = |matches: fn(&BindingKind) -> bool| {
        bindings.iter().filter(|b| matches(&b.kind)).count() as u32
    };
    let locations = |list: &[IoBinding]| {
        let used = list.iter().filter_map(|io| io.location);
        used.map(|l| l.saturating_add(1)).max().unwrap_or(0)
    };
    let varyings = match stage {
        Stage::Vertex => locations(outputs),
        Stage::Fragment => locations(inputs),
        Stage::Compute => 0,
    };
    let attributes = match stage {
        Stage::Vertex => locations(inputs),
        _ => 0,
    };
    let [x, y, z] = module.workgroup_size.unwrap_or([1; 3]);
    let shared = module
        .globals
        .iter()
        .filter(|g| g.space == Space::Workgroup);
    let shared: u32 = shared
        .map(|g| size_of(&g.ty, module).1.next_multiple_of(16))
        .sum();
    let uniform = |b: &Binding| match b.kind {
        BindingKind::UniformBuffer { size, .. } => Some(size),
        _ => None,
    };
    let largest = bindings.iter().filter_map(uniform).max().unwrap_or(0);
    let numbers = |number: fn(&Binding) -> u32| {
        let largest = bindings.iter().map(number).max();
        largest.map_or(0, |n| n.saturating_add(1))
    };
    let needed = [
        ("maxBindGroups", 4, numbers(|b| b.group)),
        ("maxBindingsPerBindGroup", 1000, numbers(|b| b.binding)),
        (
            "maxUniformBuffersPerShaderStage",
            12,
            count(|k| matches!(k, BindingKind::UniformBuffer { .. })),
        ),
        ("maxUniformBufferBindingSize", 65536, largest),
        (
            "maxStorageBuffersPerShaderStage",
            8,
            count(|k| matches!(k, BindingKind::StorageBuffer { .. } | BindingKind::Counter)),
        ),
        (
            "maxSampledTexturesPerShaderStage",
            16,
            count(|k| matches!(k, BindingKind::Texture { .. })),
        ),
        (
            "maxStorageTexturesPerShaderStage",
            4,
            count(|k| matches!(k, BindingKind::StorageTexture { .. })),
        ),
        (
            "maxSamplersPerShaderStage",
            16,
            count(|k| matches!(k, BindingKind::Sampler { .. })),
        ),
        ("maxVertexAttributes", 16, attributes),
        ("maxInterStageShaderVariables", 16, varyings),
        ("maxComputeWorkgroupStorageSize", 16384, shared),
        ("maxComputeInvocationsPerWorkgroup", 256, x * y * z),
        ("maxComputeWorkgroupSizeX", 256, x),
        ("maxComputeWorkgroupSizeY", 256, y),
        ("maxComputeWorkgroupSizeZ", 64, z),
    ];
    let above = needed
        .into_iter()
        .filter(|(_, default, value)| value > default);
    above
        .map(|(name, _, value)| RequiredLimit {
            name: name.to_string(),
            value,
        })
        .collect()
}

/// The most bytes of a value that Tint copies, or of a constant that it reads with a computed
/// index.
pub(crate) const MAX_VALUE_BYTES: u32 = 1 << 15;

/// A function that uses a variable or copies a value which is too large for Tint, or reads a
/// constant of this size with a computed index.
pub(crate) fn large_value(module: &Module) -> Option<&Function> {
    let is_large = |ty: &Type| {
        matches!(ty, Type::Array(..) | Type::Struct(_)) && size_of(ty, module).1 > MAX_VALUE_BYTES
    };
    let locals = module.functions.iter().flat_map(|f| &f.locals);
    let mut types = locals
        .map(|l| &l.ty)
        .chain(module.globals.iter().map(|g| &g.ty));
    if !types.any(is_large) {
        return None;
    }
    module.functions.iter().find(|f| {
        let is_variable = |root: Root| match root {
            Root::Local(id) => is_large(&f.locals[id].ty),
            Root::Global(g) => {
                module.globals[g].space == Space::Private && is_large(&module.globals[g].ty)
            }
        };
        let (mut read, mut written) = (false, false);
        let (mut all, mut parts) = (0, 0);
        visit_block(
            &f.body,
            &mut |e| {
                read |= matches!(e.kind, ExprKind::Var(root) if is_variable(root));
                all += u32::from(is_large(&e.ty));
                // A part of a value in memory, or a known part of a constant.
                let whole = match &e.kind {
                    ExprKind::Field(x, _) => Some(x),
                    ExprKind::Index(x, i)
                        if matches!(i.kind, ExprKind::Literal(_)) || !is_constant(x, module) =>
                    {
                        Some(x)
                    }
                    _ => None,
                };
                parts += u32::from(whole.is_some_and(|x| is_large(&x.ty)));
            },
            &mut |root| written |= is_variable(root),
        );
        read || written || all > parts
    })
}

/// `e` is a constant of the module, or a part of one.
fn is_constant(e: &Expr, module: &Module) -> bool {
    match &e.kind {
        ExprKind::Field(x, _) | ExprKind::Index(x, _) => is_constant(x, module),
        ExprKind::Var(Root::Global(g)) => module.globals[*g].space == Space::Const,
        _ => false,
    }
}

/// The alignment and the size of a type in WGSL.
pub(crate) fn size_of(ty: &Type, module: &Module) -> (u32, u32) {
    let vector = |n: u8| match n {
        1 => (4, 4),
        2 => (8, 8),
        n => (16, 4 * u32::from(n)),
    };
    match ty {
        Type::Vector(_, n) => vector(*n),
        Type::Matrix { rows, cols, .. } => {
            let (align, size) = vector(*cols);
            (align, size.next_multiple_of(align) * u32::from(*rows))
        }
        Type::Array(element, n) => {
            let (align, size) = size_of(element, module);
            (align, size.next_multiple_of(align).saturating_mul(*n))
        }
        Type::Struct(s) => {
            let fields = module.structs[*s].fields.iter();
            let (align, end) = fields.fold((4, 0u32), |(align, end), f| {
                let (a, size) = size_of(&f.ty, module);
                (align.max(a), end.next_multiple_of(a).saturating_add(size))
            });
            (align, end.next_multiple_of(align))
        }
        _ => (4, 4),
    }
}
