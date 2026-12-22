// The entries of a GPUBindGroupLayout for the bindings of a reflection.
export function layoutEntries(bindings, visibility) {
  return bindings.map(({ binding, kind }) => ({ binding, visibility, ...resource(kind) }));
}

function resource(kind) {
  switch (kind.type) {
    case "uniform-buffer":
      return { buffer: { type: "uniform", minBindingSize: kind.size } };
    case "storage-buffer":
      return { buffer: { type: kind.writable ? "storage" : "read-only-storage" } };
    case "counter":
      return { buffer: { type: "storage" } };
    case "texture": {
      const { sampleType, dimension: viewDimension, multisampled } = kind;
      return { texture: { sampleType, viewDimension, multisampled } };
    }
    case "storage-texture": {
      const { access, format, dimension: viewDimension } = kind;
      return { storageTexture: { access, format, viewDimension } };
    }
    case "sampler":
      return { sampler: { type: kind.comparison ? "comparison" : "filtering" } };
    default:
      throw new Error(`unknown binding ${kind.type}`);
  }
}
