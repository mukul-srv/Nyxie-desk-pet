"""Guarded, local-only Unsloth QLoRA seed run for Nyxie."""

from __future__ import annotations

import argparse
import ctypes
import json
import os
import subprocess
import sys
from pathlib import Path


ROOT = Path(__file__).resolve().parent
OUTPUT = ROOT / "output"
BASE_MODEL = "unsloth/Qwen2.5-1.5B-Instruct-bnb-4bit"
OLLAMA_TAG = "nyxie-qwen2.5:1.5b"
MIN_FREE_RAM = 7 * 1024**3
MIN_FREE_VRAM = int(4.5 * 1024**3)
MAX_SEQ_LENGTH = 768


def available_ram_bytes() -> int:
    if os.name == "nt":
        class MemoryStatus(ctypes.Structure):
            _fields_ = [
                ("dwLength", ctypes.c_ulong),
                ("dwMemoryLoad", ctypes.c_ulong),
                ("ullTotalPhys", ctypes.c_ulonglong),
                ("ullAvailPhys", ctypes.c_ulonglong),
                ("ullTotalPageFile", ctypes.c_ulonglong),
                ("ullAvailPageFile", ctypes.c_ulonglong),
                ("ullTotalVirtual", ctypes.c_ulonglong),
                ("ullAvailVirtual", ctypes.c_ulonglong),
                ("ullAvailExtendedVirtual", ctypes.c_ulonglong),
            ]

        status = MemoryStatus()
        status.dwLength = ctypes.sizeof(status)
        if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
            raise OSError("Windows could not report available system memory.")
        return int(status.ullAvailPhys)

    try:
        import psutil

        return int(psutil.virtual_memory().available)
    except ImportError as error:
        raise RuntimeError("Install psutil to measure free RAM on this platform.") from error


def free_vram_bytes() -> int:
    result = subprocess.run(
        [
            "nvidia-smi",
            "--query-gpu=memory.free",
            "--format=csv,noheader,nounits",
        ],
        check=True,
        capture_output=True,
        text=True,
    )
    free_mib = [int(line.strip()) for line in result.stdout.splitlines() if line.strip()]
    if not free_mib:
        raise RuntimeError("nvidia-smi did not report a GPU with available memory.")
    return max(free_mib) * 1024**2


def validate_data() -> tuple[int, int]:
    counts = []
    for filename in ("train.jsonl", "eval.jsonl"):
        path = ROOT / filename
        count = 0
        with path.open("r", encoding="utf-8") as stream:
            for line_number, line in enumerate(stream, 1):
                if not line.strip():
                    continue
                try:
                    row = json.loads(line)
                except json.JSONDecodeError as error:
                    raise ValueError(f"{filename}:{line_number}: invalid JSON: {error}") from error
                messages = row.get("messages")
                if not isinstance(messages, list) or len(messages) < 2:
                    raise ValueError(f"{filename}:{line_number}: expected a messages array.")
                if messages[0].get("role") != "user" or messages[-1].get("role") != "assistant":
                    raise ValueError(f"{filename}:{line_number}: rows must begin with user and end with assistant.")
                for message in messages:
                    if message.get("role") not in {"user", "assistant"}:
                        raise ValueError(f"{filename}:{line_number}: unsupported role.")
                    content = message.get("content")
                    if not isinstance(content, str) or not content.strip():
                        raise ValueError(f"{filename}:{line_number}: message content must be non-empty text.")
                    if message["role"] == "assistant" and any("\u0900" <= char <= "\u097f" for char in content):
                        raise ValueError(f"{filename}:{line_number}: assistant data must never contain Devanagari.")
                count += 1
        if count == 0:
            raise ValueError(f"{filename} has no examples.")
        counts.append(count)
    return counts[0], counts[1]


def require_training_headroom(quiet_session: bool) -> None:
    if not quiet_session:
        raise RuntimeError(
            "Training is opt-in and can compete with Claude/Codex. Close coding apps and Nyxie, "
            "then pass --quiet-session only when you have set aside a training window."
        )
    ram = available_ram_bytes()
    vram = free_vram_bytes()
    print(f"Available RAM: {ram / 1024**3:.2f} GiB; free GPU memory: {vram / 1024**3:.2f} GiB")
    if ram < MIN_FREE_RAM:
        raise RuntimeError(
            f"Training stopped: it requires at least {MIN_FREE_RAM / 1024**3:.0f} GiB of free system RAM "
            "to preserve Windows and coding-tool headroom."
        )
    if vram < MIN_FREE_VRAM:
        raise RuntimeError(
            f"Training stopped: it requires at least {MIN_FREE_VRAM / 1024**3:.1f} GiB of free GPU memory."
        )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--validate-only",
        action="store_true",
        help="check the local JSONL files without loading ML libraries or starting training",
    )
    parser.add_argument(
        "--quiet-session",
        action="store_true",
        help="confirm this is a dedicated training window with Claude, Codex and Nyxie closed",
    )
    args = parser.parse_args()

    train_count, eval_count = validate_data()
    print(f"Dataset valid: {train_count} train examples, {eval_count} held-out evaluation examples.")
    if args.validate_only:
        return 0

    require_training_headroom(args.quiet_session)

    # Import CUDA and training dependencies only after both resource checks pass.
    import torch
    from datasets import load_dataset
    from transformers import set_seed
    from trl import SFTConfig, SFTTrainer
    from unsloth import FastLanguageModel

    if not torch.cuda.is_available():
        raise RuntimeError("CUDA is unavailable; this run requires the laptop's NVIDIA GPU.")
    free_torch_vram, _total_torch_vram = torch.cuda.mem_get_info()
    if free_torch_vram < MIN_FREE_VRAM:
        raise RuntimeError("Free GPU memory dropped below the safety threshold before model loading.")

    set_seed(3407)
    model, tokenizer = FastLanguageModel.from_pretrained(
        model_name=BASE_MODEL,
        max_seq_length=MAX_SEQ_LENGTH,
        load_in_4bit=True,
    )
    model = FastLanguageModel.get_peft_model(
        model,
        r=8,
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
        lora_alpha=16,
        lora_dropout=0,
        bias="none",
        use_gradient_checkpointing="unsloth",
        random_state=3407,
        use_rslora=False,
    )

    def render_chat(row: dict[str, object]) -> dict[str, str]:
        messages = row["messages"]
        return {
            "text": tokenizer.apply_chat_template(
                messages,
                tokenize=False,
                add_generation_prompt=False,
            )
        }

    raw = load_dataset(
        "json",
        data_files={"train": str(ROOT / "train.jsonl"), "eval": str(ROOT / "eval.jsonl")},
    )
    train_data = raw["train"].map(render_chat, remove_columns=raw["train"].column_names, num_proc=1)
    eval_data = raw["eval"].map(render_chat, remove_columns=raw["eval"].column_names, num_proc=1)
    OUTPUT.mkdir(parents=True, exist_ok=True)

    trainer = SFTTrainer(
        model=model,
        tokenizer=tokenizer,
        train_dataset=train_data,
        eval_dataset=eval_data,
        args=SFTConfig(
            output_dir=str(OUTPUT / "checkpoints"),
            dataset_text_field="text",
            max_seq_length=MAX_SEQ_LENGTH,
            dataset_num_proc=1,
            per_device_train_batch_size=1,
            per_device_eval_batch_size=1,
            gradient_accumulation_steps=4,
            num_train_epochs=3,
            learning_rate=1e-4,
            warmup_ratio=0.05,
            logging_steps=1,
            eval_strategy="epoch",
            save_strategy="epoch",
            load_best_model_at_end=True,
            metric_for_best_model="eval_loss",
            greater_is_better=False,
            optim="adamw_8bit",
            weight_decay=0.01,
            lr_scheduler_type="linear",
            fp16=not torch.cuda.is_bf16_supported(),
            bf16=torch.cuda.is_bf16_supported(),
            seed=3407,
            report_to="none",
        ),
    )
    trainer.train()

    adapter_dir = OUTPUT / "adapter"
    adapter_dir.mkdir(parents=True, exist_ok=True)
    trainer.model.save_pretrained(str(adapter_dir))
    tokenizer.save_pretrained(str(adapter_dir))

    gguf_dir = OUTPUT / "gguf"
    model.save_pretrained_gguf(str(gguf_dir), tokenizer, quantization_method="q4_k_m")
    gguf_files = list(gguf_dir.glob("*.gguf"))
    if len(gguf_files) != 1:
        raise RuntimeError(f"Expected one exported GGUF file, found {len(gguf_files)} in {gguf_dir}.")

    modelfile = OUTPUT / "Modelfile"
    modelfile.write_text(
        "\n".join(
            [
                f"FROM {gguf_files[0].resolve().as_posix()}",
                "PARAMETER num_ctx 3072",
                "PARAMETER num_thread 2",
                "PARAMETER num_predict 90",
                "PARAMETER repeat_penalty 1.3",
                "PARAMETER temperature 0.3",
                "",
            ]
        ),
        encoding="utf-8",
    )
    print("Training and Q4_K_M export finished.")
    print(f"Register the separate local Ollama model with: ollama create {OLLAMA_TAG} -f \"{modelfile}\"")
    print("Nyxie will use this personalized tag after Ollama registers it and Nyxie restarts.")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception as error:
        print(f"Nyxie training stopped: {error}", file=sys.stderr)
        raise SystemExit(1)
