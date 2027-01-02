# Settings for each model

An icell can hold several models and switch between them on its own: a request loads the model it names and, when memory is needed, unloads the one unused for longest. Each model keeps its own settings, so a large MoE model for hard debugging and a small one for quick edits can share a 16 GB GPU without restarting anything.

This needs an icell newer than 0.7.1. To update, remove the icell on the **Servers** page and run it again; the models stay.

## From the dashboard

- **One model:** the sliders button next to a model (pages **Servers** and **Models**). Fill in the form, or choose **Flags** and paste llama-server flags such as `-c 32768 -ncmoe 20 --moe-cache-mib 4096`. An empty field follows the settings for all models, then llama.cpp. **Save and load** loads the model and tells you whether it worked.
- **All models:** **Servers**, **Model settings**. It lists every model with its settings and, when loaded, the context it really got. You can also choose how many models stay in memory at once.
- **A file:** the **File** tab of the same window shows all the settings in the format of llama-server's `--models-preset`. Edit it, open one you already have, or download it.
- **A new model:** **Get a model** has a field for flags. They are saved with the model before it loads for the first time.

Saving changed settings unloads that model and stops what it is answering; the next request loads it again. Changing how many models stay in memory restarts the engine.

## The file

```ini
[*]
; for every model
models-max = 1

[Qwen4-35B-A3B-Q4_K_M]
ctx-size = 32768
n-cpu-moe = 20
moe-cache-mib = 4096

[gemma-4-12b-it-Q4_K_M]
ctx-size = 16384
```

A section is named as the model's file, with or without `.gguf`. Keys are llama-server flags without dashes, long or short. The file is `models.ini` in the icell's models folder, so it outlives the container.

An icell accepts only settings about speed, memory and sampling. Flags that could store or expose conversations, or read other files, are refused, and so are flags that its llama.cpp version does not have.

## Other servers

For a **llama.cpp** server that you start yourself, the same windows show the settings of its models but cannot change them: edit its command or presets file. Other servers do not tell their settings.

## API

`GET /api/client/llm/servers/SERVER_ID/models-config` returns the settings. On an icell, `PUT` changes them with one of these bodies:

```json
{ "model": "gemma-4-12b-it-Q4_K_M.gguf", "flags": "-c 16384 -fa on" }
{ "model": "*", "settings": { "n-gpu-layers": "99" } }
{ "models_max": 1 }
{ "file": "[*]\nctx-size = 8192\n" }
```

Settings given for a model replace all its earlier ones. Values are text. `POST /api/client/models/run-local` takes `flags` when it downloads a model to an icell.
