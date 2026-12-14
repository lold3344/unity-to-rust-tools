//! Unity class-id → human-readable name table and asset extension
//! classification.
//!
//! The table covers the class ids commonly found in serialized project
//! assets (.prefab/.unity/.asset/...). Unknown ids surface as
//! `Class_<id>` at formatting time (`class_name_owned`) so output stays
//! informative even for engine-internal classes.

/// Unity asset extensions this crate reads.
///
/// The case is normalized when parsing: `.texture2D`, `.renderTexture`,
/// `.overrideController`, `.physicMaterial` are all supported alongside
/// their lowercase forms.
pub const KNOWN_EXTENSIONS: &[&str] = &[
    "prefab",
    "asset",
    "meta",
    "unity",
    "rendertexture",
    "anim",
    "texture2d",
    "mat",
    "physicmaterial",
    "overridecontroller",
    "flare",
];

/// Classification of an asset path by file extension (case-insensitive).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AssetExtension {
    Prefab,
    Asset,
    Meta,
    Scene,
    RenderTexture,
    Anim,
    Texture2D,
    Mat,
    PhysicMaterial,
    OverrideController,
    Flare,
}

impl AssetExtension {
    /// Human-readable name of this extension family.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prefab => "prefab",
            Self::Asset => "asset",
            Self::Meta => "meta",
            Self::Scene => "unity",
            Self::RenderTexture => "renderTexture",
            Self::Anim => "anim",
            Self::Texture2D => "texture2D",
            Self::Mat => "mat",
            Self::PhysicMaterial => "physicMaterial",
            Self::OverrideController => "overrideController",
            Self::Flare => "flare",
        }
    }

    /// Only `.meta` files are plain YAML; every other supported extension
    /// follows the Unity YAML document format (`--- !u!<class> &<fileID>`).
    pub fn is_unity_yaml(self) -> bool {
        !matches!(self, Self::Meta)
    }
}

/// Classify a path's extension (`foo.mat` → [`AssetExtension::Mat`]).
/// Returns `None` for unsupported or extension-less paths.
pub fn classify_extension(path: &std::path::Path) -> Option<AssetExtension> {
    let ext = path.extension()?.to_str()?;
    lookup_extension(ext)
}

/// Lookup by a raw extension string (without the dot, any case), e.g.
/// from a manifest: `"anim"`, `"renderTexture"` and `"Texture2d"` all
/// resolve.
pub fn lookup_extension(ext: &str) -> Option<AssetExtension> {
    match ext.to_ascii_lowercase().as_str() {
        "prefab" => Some(AssetExtension::Prefab),
        "asset" => Some(AssetExtension::Asset),
        "meta" => Some(AssetExtension::Meta),
        "unity" => Some(AssetExtension::Scene),
        "rendertexture" => Some(AssetExtension::RenderTexture),
        "anim" => Some(AssetExtension::Anim),
        "texture2d" => Some(AssetExtension::Texture2D),
        "mat" => Some(AssetExtension::Mat),
        "physicmaterial" => Some(AssetExtension::PhysicMaterial),
        "overridecontroller" => Some(AssetExtension::OverrideController),
        "flare" => Some(AssetExtension::Flare),
        _ => None,
    }
}

/// Map a Unity class id to a human-readable class name.
///
/// Unknown / engine-internal ids map to `""` here; use
/// [`class_name_owned`] for a guaranteed display string.
pub fn class_name(class_id: i64) -> &'static str {
    match class_id {
        1 => "GameObject",
        4 => "Transform",
        8 => "Behaviour",
        20 => "Camera",
        21 => "Material",
        23 => "MeshRenderer",
        25 => "Renderer",
        27 => "Texture",
        28 => "Texture2D",
        33 => "MeshFilter",
        43 => "Mesh",
        48 => "Shader",
        54 => "Rigidbody",
        64 => "MeshCollider",
        65 => "BoxCollider",
        74 => "AnimationClip",
        81 => "AudioListener",
        82 => "AudioSource",
        83 => "AudioClip",
        84 => "RenderTexture",
        89 => "Cubemap",
        90 => "Avatar",
        91 => "AnimatorController",
        95 => "Animator",
        96 => "TrailRenderer",
        104 => "RenderSettings",
        108 => "Light",
        111 => "Animation",
        114 => "MonoBehaviour",
        115 => "MonoScript",
        119 => "Projector",
        120 => "LineRenderer",
        121 => "Flare",
        123 => "Halo",
        128 => "Font",
        134 => "PhysicMaterial",
        135 => "SphereCollider",
        136 => "CapsuleCollider",
        137 => "SkinnedMeshRenderer",
        143 => "CharacterController",
        144 => "CharacterJoint",
        145 => "SpringJoint",
        146 => "HingeJoint",
        153 => "ConfigurableJoint",
        154 => "TerrainCollider",
        156 => "TerrainData",
        157 => "LightmapSettings",
        198 => "ParticleSystem",
        199 => "ParticleSystemRenderer",
        205 => "LODGroup",
        212 => "SpriteRenderer",
        213 => "Sprite",
        218 => "Terrain",
        220 => "LensFlare",
        221 => "AnimatorOverrideController",
        222 => "CanvasRenderer",
        223 => "Canvas",
        224 => "RectTransform",
        225 => "CanvasGroup",
        258 => "LightProbes",
        259 => "LightingDataAsset",
        320 => "PlayableDirector",
        1001 => "PrefabInstance",
        850595691 => "LightingSettings",
        1660057539 => "SceneRoots",
        _ => "",
    }
}

/// Same as [`class_name`], but never returns `""`: unknown ids become
/// `"Class_<id>"`.
#[must_use]
pub fn class_name_owned(class_id: i64) -> String {
    let n = class_name(class_id);
    if n.is_empty() {
        format!("Class_{class_id}")
    } else {
        n.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_classes() {
        assert_eq!(class_name(1), "GameObject");
        assert_eq!(class_name(43), "Mesh");
        assert_eq!(class_name(74), "AnimationClip");
        assert_eq!(class_name_owned(84), "RenderTexture");
        assert_eq!(class_name_owned(134), "PhysicMaterial");
        assert_eq!(class_name_owned(121), "Flare");
        assert_eq!(class_name_owned(221), "AnimatorOverrideController");
    }

    #[test]
    fn unknown_class_fallback() {
        assert_eq!(class_name(50_000), "");
        assert_eq!(class_name_owned(50_000), "Class_50000");
    }

    #[test]
    fn extension_lookup() {
        use std::path::Path;
        assert_eq!(
            classify_extension(Path::new("a.prefab")),
            Some(AssetExtension::Prefab)
        );
        assert_eq!(
            classify_extension(Path::new("/tmp/level.unity")),
            Some(AssetExtension::Scene)
        );
        assert_eq!(
            classify_extension(Path::new("tex.texture2D")),
            Some(AssetExtension::Texture2D)
        );
        assert_eq!(
            classify_extension(Path::new("x.overrideController")),
            Some(AssetExtension::OverrideController)
        );
        assert_eq!(
            classify_extension(Path::new("p.physicMaterial")),
            Some(AssetExtension::PhysicMaterial)
        );
        assert_eq!(
            classify_extension(Path::new("f.flare")),
            Some(AssetExtension::Flare)
        );
        assert_eq!(classify_extension(Path::new("readme.md")), None);
        assert_eq!(lookup_extension("META"), Some(AssetExtension::Meta));
    }
}
