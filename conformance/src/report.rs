//! The result of a case: one class for each pair of runs.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::case::Reference;
use crate::compare::Comparison;

/// Where a run came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Target {
    Reference(Reference),
    /// The WGSL through wgpu.
    Wgpu(Backend),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Backend {
    Vulkan,
    Dx12,
    Metal,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Target::Reference(Reference::D3d9) => "d3d9",
            Target::Reference(Reference::D3d11) => "d3d11",
            Target::Reference(Reference::D3d12) => "d3d12",
            Target::Wgpu(Backend::Vulkan) => "wgpu-vulkan",
            Target::Wgpu(Backend::Dx12) => "wgpu-dx12",
            Target::Wgpu(Backend::Metal) => "wgpu-metal",
        })
    }
}

/// How a pair of runs ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Class {
    Match,
    Mismatch,
    /// wgslift gave a diagnostic. This is not a success.
    Unsupported,
    /// The reference compiler gave an error.
    ReferenceRejects,
    /// naga or wgpu rejected the WGSL.
    WgslInvalid,
    /// The case, a driver or the harness failed.
    ExecutionError,
    Timeout,
}

impl Class {
    pub const ALL: [Class; 7] = [
        Class::Match,
        Class::Mismatch,
        Class::Unsupported,
        Class::ReferenceRejects,
        Class::WgslInvalid,
        Class::ExecutionError,
        Class::Timeout,
    ];
}

impl fmt::Display for Class {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self, f)
    }
}

/// Why a run has no output.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub class: Class,
    pub detail: String,
    /// The device is gone and must be created again.
    pub lost: bool,
}

impl Failure {
    pub fn new(class: Class, detail: impl Into<String>) -> Failure {
        Failure {
            class,
            detail: detail.into(),
            lost: false,
        }
    }

    pub fn execution(detail: impl Into<String>) -> Failure {
        Failure::new(Class::ExecutionError, detail)
    }

    pub fn lost(detail: impl Into<String>) -> Failure {
        Failure {
            lost: true,
            ..Failure::execution(detail)
        }
    }
}

impl From<String> for Failure {
    fn from(detail: String) -> Failure {
        Failure::execution(detail)
    }
}

/// Two runs of one case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pair {
    pub left: Target,
    pub right: Target,
    pub class: Class,
    /// The compiler message or the error.
    pub detail: String,
    /// The side that the error comes from, when it has one.
    pub failed: Option<Target>,
    /// The numbers, when both sides have an output.
    pub comparison: Option<Comparison>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub name: String,
    pub pairs: Vec<Pair>,
    pub milliseconds: u64,
    /// The WGSL, when a pair is a mismatch or the WGSL is invalid.
    pub wgsl: Option<String>,
}

impl Report {
    /// A report for a case that never ran: one pair with the same class.
    pub fn failed(name: &str, class: Class, detail: impl Into<String>, targets: &[Target]) -> Self {
        let left = targets
            .first()
            .copied()
            .unwrap_or(Target::Wgpu(Backend::Vulkan));
        let right = targets.last().copied().unwrap_or(left);
        Report {
            name: name.to_string(),
            pairs: vec![Pair {
                left,
                right,
                class,
                detail: detail.into(),
                failed: None,
                comparison: None,
            }],
            milliseconds: 0,
            wgsl: None,
        }
    }

    /// True for a wrong or invalid translation.
    pub fn is_failure(&self) -> bool {
        self.has(&[Class::Mismatch, Class::WgslInvalid])
    }

    pub fn has(&self, classes: &[Class]) -> bool {
        self.pairs.iter().any(|p| classes.contains(&p.class))
    }
}
