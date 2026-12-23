// The graphics device of the page. It has every feature and limit that a shader can use,
// so a new shader never needs a new device.

const FEATURES = [
  "timestamp-query", "subgroups", "primitive-index", "clip-distances", "float32-filterable",
  "texture-formats-tier1", "texture-formats-tier2", "bgra8unorm-storage",
];
const LIMITS = [
  "maxStorageBuffersPerShaderStage", "maxStorageBuffersInVertexStage",
  "maxStorageBuffersInFragmentStage", "maxStorageTexturesPerShaderStage",
  "maxStorageTexturesInVertexStage", "maxStorageTexturesInFragmentStage",
  "maxSampledTexturesPerShaderStage", "maxSamplersPerShaderStage",
  "maxUniformBuffersPerShaderStage", "maxBindingsPerBindGroup", "maxInterStageShaderVariables",
  "maxColorAttachments", "maxColorAttachmentBytesPerSample", "maxComputeWorkgroupStorageSize",
  "maxComputeInvocationsPerWorkgroup", "maxComputeWorkgroupSizeX", "maxComputeWorkgroupSizeY",
  "maxComputeWorkgroupSizeZ",
];

const failure = (reason, message) => Object.assign(new Error(message), { reason });

// Rejects with an Error that has a `reason`: "no-webgpu", "no-adapter" or "no-device".
export async function openDevice() {
  if (!navigator.gpu) throw failure("no-webgpu", "This browser has no WebGPU.");
  const adapter = await navigator.gpu.requestAdapter();
  if (!adapter) throw failure("no-adapter", "The browser found no graphics adapter for WebGPU.");
  const limits = LIMITS.filter((name) => adapter.limits[name] !== undefined);
  const device = await adapter.requestDevice({
    requiredFeatures: FEATURES.filter((name) => adapter.features.has(name)),
    requiredLimits: Object.fromEntries(limits.map((name) => [name, adapter.limits[name]])),
  }).catch((e) => { throw failure("no-device", e.message); });
  return {
    device,
    features: device.features,
    limits: device.limits,
    timestamps: device.features.has("timestamp-query"),
    lost: device.lost.then(({ reason, message }) => ({ reason, message })),
  };
}
