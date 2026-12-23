//! A Bevy material with a pixel shader in HLSL.

mod hlsl;

use bevy::prelude::*;
use bevy::render::render_resource::AsBindGroup;
use bevy::shader::ShaderRef;

#[derive(Asset, TypePath, AsBindGroup, Clone)]
struct RimMaterial {
    #[uniform(0)]
    color: LinearRgba,
    #[uniform(0)]
    rim: LinearRgba,
}

impl Material for RimMaterial {
    fn fragment_shader() -> ShaderRef {
        "shaders/rim.hlsl".into()
    }
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RimMaterial>>,
) {
    commands.spawn((
        Mesh3d(meshes.add(Sphere::new(1.0))),
        MeshMaterial3d(materials.add(RimMaterial {
            color: LinearRgba::rgb(0.9, 0.5, 0.2),
            rim: LinearRgba::rgb(0.05, 0.1, 0.3),
        })),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 1.0, 4.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn main() {
    App::new()
        .add_plugins((
            DefaultPlugins,
            hlsl::HlslPlugin,
            MaterialPlugin::<RimMaterial>::default(),
        ))
        .add_systems(Startup, setup)
        .run();
}

#[cfg(test)]
mod tests {
    use bevy::asset::LoadState;

    use super::*;

    #[test]
    fn the_loader_gives_wgsl_for_a_material() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Shader>()
            .add_plugins(hlsl::HlslPlugin);
        let server = app.world().resource::<AssetServer>().clone();
        let shader: Handle<Shader> = server.load("shaders/rim.hlsl");
        let start = std::time::Instant::now();
        while !matches!(server.load_state(&shader), LoadState::Loaded) {
            app.update();
            let state = server.load_state(&shader);
            assert!(!state.is_failed(), "{state:?}");
            assert!(start.elapsed().as_secs() < 60, "{state:?}");
        }
        app.update();
        let shaders = app.world().resource::<Assets<Shader>>();
        let wgsl = shaders.get(&shader).expect("the shader").source.as_str();
        assert!(
            wgsl.contains("@group(3) @binding(0) var<uniform>"),
            "{wgsl}"
        );
        assert!(wgsl.contains("@location(1)"), "{wgsl}");
        naga::front::wgsl::parse_str(wgsl).unwrap();
    }
}
