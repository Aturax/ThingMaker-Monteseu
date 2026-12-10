"""ThingMaker: the one call the Ideogram code makes into this newer MFLUX module.

ThingMaker always passes a local model folder, which this returns as given;
without one it is the model's own name, as MFLUX 0.24 resolves it.
"""


class PrequantizedResolution:
    @staticmethod
    def weights_root(model_config, model_path, quantize, has_loras=False, bake_lora=True, upstream_patterns=None, saved_subdirs=None):
        return model_path if model_path else model_config.model_name
