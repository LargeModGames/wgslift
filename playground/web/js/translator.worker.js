import init, { entry_points, translate } from "../pkg/wgslift_playground.js";

const calls = { translate, entryPoints: entry_points };
const ready = init();
ready.then(() => postMessage({ ready: true }), (e) => postMessage({ failed: String(e) }));

// The browser compiles a function of the module at its first call. That is not a part of
// the time that the page shows, so the first translations run twice.
let cold = 4;

onmessage = async ({ data: { name, settings, source } }) => {
  await ready;
  try {
    if (name === "translate" && cold-- > 0) translate(settings, source);
    postMessage({ result: calls[name](settings, source) });
  } catch (e) {
    const trap = e instanceof WebAssembly.RuntimeError || e instanceof RangeError;
    postMessage({ error: String(e), trap });
  }
};
