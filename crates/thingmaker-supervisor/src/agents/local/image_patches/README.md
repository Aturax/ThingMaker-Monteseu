# Image engine patches

ThingMaker installs the MFLUX release from PyPI (`MFLUX_VERSION` in
`images.rs`). Some models need code that release does not have yet. ThingMaker
keeps that code here, and the supervisor builds it into its executable
(`image_patches.rs`). Before a picture is made, the files are written to
`engine/thingmaker-patches/` in the image folder. The files MFLUX installed
are never changed, and MFLUX's own commands work as installed.

## Ideogram 4.6 (`ideogram46_generate.py`)

MFLUX 0.24.0 runs Ideogram 4 but not Ideogram 4.6. `ideogram46_generate.py`
takes the options ThingMaker gives every image command (`--model`,
`--prompt`, `--width`, `--height`, `--seed`, `--output`, `--low-ram`). It maps
`overlay/` over the installed MFLUX for its own process only, with an import
finder that is consulted first. A module in `overlay/` is loaded from there;
every other module comes from the installed MFLUX.

The code in `overlay/` comes from DiffusionBear's vendored MFLUX, at
<https://github.com/OuincheWinch/DiffusionBear>, commit
`55f415ac17bf2e5bb9c353ac06828ed3e1e2a8ca`, in `packaging/vendor/mflux-src/mflux/`:

- the whole `models/ideogram4/` package, without its `cli/` and README;
- `models/flux2/model/flux2_text_encoder/qwen3_text_encoder.py` and
  `models/common_models/qwen3_vl/qwen3_vl_{attention,decoder_layer,mlp}.py`,
  which add the `linear_class` and `interleave_layers` options the Ideogram
  text encoder uses.

ThingMaker made two changes:

- **`models/ideogram4/variants/txt2img/ideogram46.py`:** when the model's
  `drop_text_encoder` attribute is set, the text encoder is released once the
  prompt is encoded. ThingMaker sets it with `--low-ram`. This brings the
  memory used while the picture is drawn down from about 9.8 GB to about
  5.8 GB.
- **`models/common/resolution/prequantized_resolution.py`:** this is
  ThingMaker's own code. It stands in for a module that is newer than MFLUX
  0.24, and keeps only the one call the Ideogram code makes: a model folder
  given on the command line is used as given.

MFLUX is © Filip Strand and the mflux-community contributors, under the MIT
licence. DiffusionBear is © Ouinche, under the MIT licence (`LICENSE-DiffusionBear`).

When a later MFLUX release runs Ideogram 4.6 itself, delete this patch and use
that release's command.

The model's weights are not part of this patch. They are
`Ouinche/Ideogram-4.6-dev-MLX-4bit`, an unofficial 4-bit conversion under
Ideogram's non-commercial licence, downloaded from Hugging Face when someone
asks for them.
