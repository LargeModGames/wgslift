//! Loads `.hlsl` files as Bevy shaders.

use std::collections::HashMap;
use std::path::Path;

use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use wgslift::syntax::IncludeResolver;
use wgslift::{Bindings, Options, RegisterShifts, Target};

pub struct HlslPlugin;

impl Plugin for HlslPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset_loader::<HlslLoader>();
    }
}

/// Translates the pixel shader `main` of a file to a material for 3D meshes.
#[derive(Default, TypePath)]
struct HlslLoader;

/// The included files that were read, and the name of one that is needed.
#[derive(Default)]
struct Includes {
    files: HashMap<String, String>,
    missing: Option<String>,
}

impl IncludeResolver for Includes {
    fn resolve(
        &mut self,
        path: &str,
        _angled: bool,
        includer: &str,
    ) -> Result<(String, String), String> {
        let file = Path::new(includer).with_file_name(path);
        let name = file.to_string_lossy().replace('\\', "/");
        match self.files.get(&name) {
            Some(text) => Ok((name, text.clone())),
            None => {
                self.missing = Some(name.clone());
                Err(format!("cannot find `{name}`"))
            }
        }
    }
}

fn options(includes: &mut Includes) -> Options<'_> {
    let same = RegisterShifts {
        b: 0,
        t: 0,
        s: 0,
        u: 0,
        ..Default::default()
    };
    let location = |(semantic, location): (&str, u32)| (semantic.to_string(), location);
    Options {
        // The group of materials. In the source, `register(t1)` is `#[texture(1)]`.
        group: bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32,
        bindings: Bindings::Registers(same),
        // The outputs of the vertex shader of Bevy.
        locations: [("WORLDPOS", 0), ("NORMAL", 1), ("TEXCOORD", 2)]
            .map(location)
            .to_vec(),
        target: Target::Naga,
        includes: Some(includes),
        ..Default::default()
    }
}

impl AssetLoader for HlslLoader {
    type Asset = Shader;
    type Settings = ();
    type Error = BevyError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        load_context: &mut LoadContext<'_>,
    ) -> Result<Shader, BevyError> {
        let mut source = Vec::new();
        reader.read_to_end(&mut source).await?;
        let source = String::from_utf8(source)?;
        let path = load_context.path().to_string().replace('\\', "/");
        let mut includes = Includes::default();
        loop {
            let error = match wgslift::translate(&path, &source, options(&mut includes)) {
                Ok(output) => return Ok(Shader::from_wgsl(output.wgsl, path)),
                Err(failed) => failed.to_string(),
            };
            // Read the file that is missing and start again. Bevy then also watches it.
            let Some(name) = includes.missing.take() else {
                return Err(error.into());
            };
            let bytes = load_context.read_asset_bytes(&name).await?;
            includes.files.insert(name, String::from_utf8(bytes)?);
        }
    }

    fn extensions(&self) -> &[&str] {
        &["hlsl"]
    }
}
