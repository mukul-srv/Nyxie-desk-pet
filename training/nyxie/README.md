# Nyxie QLoRA seed run

This local seed set teaches Nyxie's reply style and language preference. It contains synthetic examples based on Mukul's confirmed preferences; it contains no notification text, real files, or private conversations. The examples do not train desktop actions or approvals. Rust tool checks remain the authority for those actions.

The set is intentionally small and synthetic, based on the confirmed preferences gathered in this conversation. It contains no notification text or private messages. Add only examples that reflect preferences Mukul has clearly stated. The application still enforces English by default and blocks Devanagari independently of the model weights.

## Validate without loading a model

From the repository root:

```powershell
py -3.12 training\nyxie\train.py --validate-only
```

## Dedicated training window

Unsloth supports Windows and Python 3.12. Use a separate virtual environment so training packages cannot change Nyxie's runtime or the other coding tools:

```powershell
py -3.12 -m venv training\nyxie\.venv
training\nyxie\.venv\Scripts\python.exe -m pip install --upgrade pip
training\nyxie\.venv\Scripts\python.exe -m pip install unsloth
```

Only train after closing Claude, Codex, Nyxie, and other GPU-heavy apps. The script requires an explicit `--quiet-session` flag, at least 7 GiB of free system RAM, and at least 4.5 GiB of free GPU memory before loading Torch or the model. It uses batch size 1, gradient checkpointing, a 768-token limit, and QLoRA on Qwen2.5 1.5B. The conservative memory gates remain to keep training from competing with Windows or other coding tools.

```powershell
training\nyxie\.venv\Scripts\python.exe training\nyxie\train.py --quiet-session
```

The run saves a LoRA adapter, exports Q4_K_M GGUF, and writes a local Ollama `Modelfile` under `training\nyxie\output`. Register it as a separate model, leaving the base tag intact:

```powershell
ollama create nyxie-qwen2.5:1.5b -f "training\nyxie\output\Modelfile"
```

Restart Nyxie after registering the custom tag. Its model selection will prefer the personalized tag when available and fall back to `qwen2.5:1.5b` otherwise. Compare several prompts from `eval.jsonl` against the base model before making the adapter your daily model. Never put real notification contents or sensitive personal messages in the training files.

Hardware-fit check (2026-12-07, llmfit 1.1.22): Ryzen 7 7735HS, 15.25 GiB RAM, RTX 4050 Laptop GPU with 6 GiB VRAM. The older check scored `Qwen/Qwen2.5-3B` at Q6_K as Good for llama.cpp; however, Nyxie's idle voice profile showed that routine app commands should not prewarm a 3B model. Nyxie now defaults to Qwen2.5 1.5B, which Ollama lists at about 986 MB on disk and with tool support. The 3B tag remains installed as a manual rollback option. Model-fit figures are estimates, not measured speech or tool-call accuracy.

The seed set contains 32 training and 8 held-out examples. Training has not been run: on 2026-12-07, the machine had 2.31 GiB free RAM, below the script's 7 GiB gate. Run it only in a quiet session after the machine has enough free memory; it stops before importing training libraries when the gate is not met.

## Why Colibri is not used here

Qwen2.5 1.5B is a dense model. Colibri is a sparse Mixture-of-Experts runtime, not a pruning tool for dense models; its current [upstream project](https://github.com/uv-genai/colibri) targets GLM-5.2 744B MoE and documents roughly 25 GiB RAM plus 370 GB of model storage. It cannot select parts of this dense Qwen or replace QLoRA. Keep the compact Ollama model and train a small adapter in a separate quiet session instead.

## Parakeet and Handy (desk check, 2026-12-08)

- Parakeet TDT 0.6b v3 is published as covering 25 European languages ([model card](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3)). Hindi is not a European language, so it is not a candidate for Nyxie's mixed Hindi and English speech.
- Handy is a separate dictation app that runs Whisper and Parakeet models, not a library to embed. This comes from general knowledge and was not checked.
- Kept: Moonshine for English-only, Nemotron streaming for Hindi and mixed speech. Neither was benchmarked against alternatives with Mukul's voice.
