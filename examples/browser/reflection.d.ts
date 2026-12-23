// The types of the `reflection` that the module gives. A file of `wgslift --reflect` also has
// `version: 1` and `stage: "vertex" | "fragment" | "compute"`. test.mjs compares this file with
// what the module gives.

export interface Reflection {
  entryPoint: string;
  bindings: Binding[];
  inputs: InOut[];
  outputs: InOut[];
  workgroupSize: [number, number, number] | null;
  // GPUFeatureName
  features: string[];
  limits: Limit[];
}

export interface Binding {
  name: string;
  arrayIndex: number | null;
  group: number;
  binding: number;
  register: Register | null;
  kind: Kind;
}

export interface Register {
  class: "b" | "t" | "s" | "u" | "c" | "i";
  index: number;
  space: number;
}

export type Kind =
  | { type: "uniform-buffer"; size: number; members: Member[] }
  | { type: "storage-buffer"; writable: boolean; stride: number; element: Layout }
  | { type: "counter" }
  | { type: "texture"; dimension: Dimension; sampleType: SampleType; multisampled: boolean }
  // `format` is a GPUTextureFormat.
  | { type: "storage-texture"; dimension: Dimension; format: string; access: Access }
  | { type: "sampler"; samplerType: "filtering" | "non-filtering" | "comparison" };

export type Dimension = "1d" | "2d" | "2d-array" | "3d" | "cube" | "cube-array";
export type SampleType = "float" | "unfilterable-float" | "depth" | "sint" | "uint";
export type Access = "read-only" | "write-only" | "read-write";

export interface Member {
  name: string;
  offset: number;
  register: Register | null;
  // The bytes of the value in the source.
  default: number[] | null;
  layout: Layout;
}

export type Layout =
  | { size: number; type: "vector"; scalar: Scalar; components: number }
  | { size: number; type: "matrix"; scalar: Scalar; rows: number; columns: number; stride: number; columnMajor: boolean }
  | { size: number; type: "array"; len: number; stride: number; element: Layout }
  | { size: number; type: "struct"; name: string; members: Member[] };

export type Scalar = "bool" | "int" | "uint" | "float";

export interface InOut {
  name: string;
  semantic: string;
  location: number | null;
  builtin: string | null;
  interpolation: string | null;
  wgslType: string;
}

export interface Limit {
  name: string;
  value: number;
}
