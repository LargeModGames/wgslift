// What a reflection says about bindings, in the words of WebGPU.

export const nameOf = ({ name, arrayIndex: index }) => (index === null ? name : `${name}[${index}]`);

export const registerOf = ({ register }) => (register
  ? `${register.class}${register.index}${register.space ? `, space${register.space}` : ""}` : null);

// `vec3<f32>` as [3, "f32"].
export const vectorOf = (type) => {
  const parts = /^vec(\d)<(\w+)>$/.exec(type);
  return parts ? [+parts[1], parts[2]] : [1, type];
};

export function layoutEntry({ binding, kind }, visibility) {
  const entry = { binding, visibility };
  switch (kind.type) {
    case "uniform-buffer":
      return { ...entry, buffer: { type: "uniform", minBindingSize: kind.size } };
    case "storage-buffer":
      return { ...entry, buffer: { type: kind.writable ? "storage" : "read-only-storage" } };
    case "counter":
      return { ...entry, buffer: { type: "storage" } };
    case "sampler":
      return { ...entry, sampler: { type: kind.samplerType } };
    case "texture":
      return { ...entry, texture: {
        sampleType: kind.sampleType, viewDimension: kind.dimension,
        multisampled: kind.multisampled,
      } };
    case "storage-texture":
      return { ...entry, storageTexture: {
        access: kind.access, format: kind.format, viewDimension: kind.dimension,
      } };
  }
}

// The bytes of a texel. A depth or packed format counts as 4.
export function texelBytes(format) {
  const parts = /^(rgba|bgra|rg|r)(8|16|32)/.exec(format);
  return parts ? parts[1].length * parts[2] / 8 : 4;
}

// The filter and the address mode come from the example, or else from the name, such as
// `pointClamp`. A sampler of Direct3D 9 has the name of its texture.
export function samplerOf(name, { samplerType }, given = {}) {
  const comparison = samplerType === "comparison";
  const filter = samplerType === "non-filtering" ? "nearest"
    : given.filter ?? (/point|nearest/i.test(name) ? "nearest" : "linear");
  const address = given.address ?? (/clamp|edge/i.test(name) || comparison ? "clamp-to-edge"
    : /mirror/i.test(name) ? "mirror-repeat" : "repeat");
  const [u, v = u] = [address].flat();
  const text = [filter, ...new Set([u, v])].join(", ");
  return {
    text: comparison ? `less or equal, ${text}` : text,
    descriptor: {
      magFilter: filter, minFilter: filter, mipmapFilter: filter,
      addressModeU: u, addressModeV: v, addressModeW: v, maxAnisotropy: given.anisotropy ?? 1,
      ...(comparison ? { compare: "less-equal" } : {}),
    },
  };
}
