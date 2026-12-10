"""ThingMaker's Ideogram 4.6 command for the stock MFLUX it installs.

MFLUX's PyPI release runs Ideogram 4 but not 4.6. DiffusionBear's MFLUX fork
(MIT) adds 4.6; ThingMaker carries that model's code in `overlay/` and maps it
over the installed MFLUX for this process only, so the engine's own files and
commands stay as installed. Takes the options ThingMaker passes to every image
command and prints MFLUX's step bar.
"""

import argparse
import gc
import importlib.abc
import importlib.util
import sys
from pathlib import Path

OVERLAY = Path(__file__).resolve().parent / "overlay"


class _Overlay(importlib.abc.MetaPathFinder):
    """Loads a module from `overlay/` when ThingMaker carries its own copy."""

    def find_spec(self, fullname, path=None, target=None):
        if not fullname.startswith("mflux."):
            return None
        base = OVERLAY.joinpath(*fullname.split("."))
        if (base / "__init__.py").is_file():
            return importlib.util.spec_from_file_location(fullname, base / "__init__.py", submodule_search_locations=[str(base)])
        if base.with_suffix(".py").is_file():
            return importlib.util.spec_from_file_location(fullname, base.with_suffix(".py"))
        return None


def _install_overlay() -> None:
    sys.meta_path.insert(0, _Overlay())
    from mflux.models.common.config import model_config

    # The model entry MFLUX 0.24 lacks, as DiffusionBear's fork defines it.
    if "ideogram-4.6-dev-fp8" not in model_config.AVAILABLE_MODELS:
        model_config.AVAILABLE_MODELS["ideogram-4.6-dev-fp8"] = model_config.ModelConfig(
            priority=25,
            aliases=["ideogram-4.6-dev-fp8", "ideogram46-dev-fp8", "ideogram46", "ideogram-4.6"],
            model_name="ideogram-ai/Ideogram-4.6-dev-fp8",
            base_model=None,
            controlnet_model=None,
            custom_transformer_model=None,
            num_train_steps=None,
            max_sequence_length=2048,
            supports_guidance=False,
            requires_sigma_shift=False,
        )
        model_config.ModelConfig.ideogram46_dev_fp8 = staticmethod(lambda: model_config.AVAILABLE_MODELS["ideogram-4.6-dev-fp8"])


def main() -> int:
    parser = argparse.ArgumentParser(prog="ideogram46-generate")
    parser.add_argument("--model", required=True, help="The model folder.")
    parser.add_argument("--base-model", default="ideogram-4.6")
    parser.add_argument("--prompt", required=True)
    parser.add_argument("--width", type=int, default=1024)
    parser.add_argument("--height", type=int, default=1024)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--steps", type=int, default=10)
    parser.add_argument("--output", required=True)
    parser.add_argument("--low-ram", action="store_true", help="Drop the text encoder once the prompt is read.")
    parser.add_argument("--no-exif", action="store_true")
    args = parser.parse_args()

    _install_overlay()
    import mlx.core as mx

    from mflux.models.ideogram4.variants.txt2img.ideogram46 import Ideogram46

    if args.low_ram:
        # MLX keeps freed buffers for reuse; a small cache leaves room for the next stage.
        mx.set_cache_limit(1024**3)
    model = Ideogram46(model_path=args.model)
    model.drop_text_encoder = args.low_ram
    image = model.generate_image(seed=args.seed, prompt=args.prompt, num_inference_steps=args.steps, width=args.width, height=args.height)
    del model
    gc.collect()
    image.save(path=args.output, export_json_metadata=False)
    return 0


if __name__ == "__main__":
    sys.exit(main())
