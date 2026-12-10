//! The engine patches ThingMaker carries for models the installed MFLUX
//! release cannot run yet (`image_patches/README.md` says what each one is and
//! where its code comes from). They are part of this executable and are
//! written to the engine's folder before a picture is made ([`install`]); the
//! files MFLUX installed are never changed.

use std::{fs, io, path::Path};

/// Every file of the patches, by its path inside the patch folder. A test
/// keeps this list the same as the files in `image_patches/`.
pub const FILES: &[(&str, &str)] = &[
    ("LICENSE-DiffusionBear", include_str!("image_patches/LICENSE-DiffusionBear")),
    ("README.md", include_str!("image_patches/README.md")),
    ("ideogram46_generate.py", include_str!("image_patches/ideogram46_generate.py")),
    ("overlay/mflux/models/common/resolution/prequantized_resolution.py", include_str!("image_patches/overlay/mflux/models/common/resolution/prequantized_resolution.py")),
    ("overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_attention.py", include_str!("image_patches/overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_attention.py")),
    ("overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_decoder_layer.py", include_str!("image_patches/overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_decoder_layer.py")),
    ("overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_mlp.py", include_str!("image_patches/overlay/mflux/models/common_models/qwen3_vl/qwen3_vl_mlp.py")),
    ("overlay/mflux/models/flux2/model/flux2_text_encoder/qwen3_text_encoder.py", include_str!("image_patches/overlay/mflux/models/flux2/model/flux2_text_encoder/qwen3_text_encoder.py")),
    ("overlay/mflux/models/ideogram4/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/__init__.py")),
    ("overlay/mflux/models/ideogram4/ideogram46_initializer.py", include_str!("image_patches/overlay/mflux/models/ideogram4/ideogram46_initializer.py")),
    ("overlay/mflux/models/ideogram4/ideogram4_initializer.py", include_str!("image_patches/overlay/mflux/models/ideogram4/ideogram4_initializer.py")),
    ("overlay/mflux/models/ideogram4/latent_creator/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/latent_creator/__init__.py")),
    ("overlay/mflux/models/ideogram4/latent_creator/ideogram4_latent_creator.py", include_str!("image_patches/overlay/mflux/models/ideogram4/latent_creator/ideogram4_latent_creator.py")),
    ("overlay/mflux/models/ideogram4/model/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/__init__.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_scheduler/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_scheduler/__init__.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_scheduler/scheduler.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_scheduler/scheduler.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/__init__.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/caption.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/caption.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/prompt_encoder.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/prompt_encoder.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/text_encoder.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/text_encoder.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/tokenizer.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_text_encoder/tokenizer.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/__init__.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/attention.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/attention.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/config.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/config.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/feed_forward.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/feed_forward.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/fp8_linear.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/fp8_linear.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/modulation.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/modulation.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/rope_embedder.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/rope_embedder.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/transformer.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/transformer.py")),
    ("overlay/mflux/models/ideogram4/model/ideogram4_transformer/transformer_block.py", include_str!("image_patches/overlay/mflux/models/ideogram4/model/ideogram4_transformer/transformer_block.py")),
    ("overlay/mflux/models/ideogram4/variants/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/variants/__init__.py")),
    ("overlay/mflux/models/ideogram4/variants/txt2img/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/variants/txt2img/__init__.py")),
    ("overlay/mflux/models/ideogram4/variants/txt2img/ideogram4.py", include_str!("image_patches/overlay/mflux/models/ideogram4/variants/txt2img/ideogram4.py")),
    ("overlay/mflux/models/ideogram4/variants/txt2img/ideogram46.py", include_str!("image_patches/overlay/mflux/models/ideogram4/variants/txt2img/ideogram46.py")),
    ("overlay/mflux/models/ideogram4/weights/__init__.py", include_str!("image_patches/overlay/mflux/models/ideogram4/weights/__init__.py")),
    ("overlay/mflux/models/ideogram4/weights/ideogram46_weight_definition.py", include_str!("image_patches/overlay/mflux/models/ideogram4/weights/ideogram46_weight_definition.py")),
    ("overlay/mflux/models/ideogram4/weights/ideogram4_lora_mapping.py", include_str!("image_patches/overlay/mflux/models/ideogram4/weights/ideogram4_lora_mapping.py")),
    ("overlay/mflux/models/ideogram4/weights/ideogram4_weight_definition.py", include_str!("image_patches/overlay/mflux/models/ideogram4/weights/ideogram4_weight_definition.py")),
    ("overlay/mflux/models/ideogram4/weights/ideogram4_weight_mapping.py", include_str!("image_patches/overlay/mflux/models/ideogram4/weights/ideogram4_weight_mapping.py")),
];

/// The file that says which patches a folder holds.
const MARKER: &str = ".thingmaker-patches";

/// A fingerprint of every file above (FNV-1a), to tell an up-to-date copy
/// from one an earlier ThingMaker wrote.
fn fingerprint() -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (path, text) in FILES {
        for byte in path.bytes().chain([0]).chain(text.bytes()).chain([0]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

/// Writes the patches to `dir` unless it already holds these ones. A copy
/// from another ThingMaker version is replaced whole; the new one is made
/// beside it and moved into place, so `dir` is never half-written.
pub fn install(dir: &Path) -> io::Result<()> {
    let wanted = fingerprint();
    if fs::read_to_string(dir.join(MARKER)).is_ok_and(|text| text.trim() == wanted) {
        return Ok(());
    }
    let parent = dir.parent().ok_or_else(|| io::Error::other("the patch folder has no parent"))?;
    let name = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let fresh = parent.join(format!(".{name}-{}", uuid::Uuid::new_v4().simple()));
    let written = (|| {
        for (path, text) in FILES {
            let target = fresh.join(path);
            if let Some(folder) = target.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(target, text)?;
        }
        fs::write(fresh.join(MARKER), &wanted)
    })();
    if let Err(error) = written {
        let _ = fs::remove_dir_all(&fresh);
        return Err(error);
    }
    match fs::remove_dir_all(dir) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => {
            let _ = fs::remove_dir_all(&fresh);
            return Err(error);
        }
    }
    fs::rename(&fresh, dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files_on_disk(root: &Path, dir: &Path, found: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "__pycache__" {
                    files_on_disk(root, &path, found);
                }
            } else if name != ".DS_Store" && !name.ends_with(".pyc") {
                found.push(path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }

    #[test]
    fn the_list_has_every_patch_file() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/agents/local/image_patches");
        let mut found = Vec::new();
        files_on_disk(&root, &root, &mut found);
        found.sort();
        let listed: Vec<String> = FILES.iter().map(|(path, _)| path.to_string()).collect();
        assert_eq!(listed, found, "image_patches.rs lists the files in image_patches/");
    }

    #[test]
    fn patches_are_written_once_and_replaced_when_they_change() {
        let dir = tempfile::tempdir().unwrap();
        let patches = dir.path().join("thingmaker-patches");
        install(&patches).unwrap();
        assert!(patches.join("ideogram46_generate.py").is_file());
        assert!(patches.join("overlay/mflux/models/ideogram4/variants/txt2img/ideogram46.py").is_file());
        // An up-to-date copy is left alone.
        fs::write(patches.join("left-alone"), "").unwrap();
        install(&patches).unwrap();
        assert!(patches.join("left-alone").is_file());
        // One an earlier version wrote is replaced whole.
        fs::write(patches.join(MARKER), "older").unwrap();
        install(&patches).unwrap();
        assert!(!patches.join("left-alone").exists() && patches.join("ideogram46_generate.py").is_file());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no half-written copy is left beside it");
    }
}
