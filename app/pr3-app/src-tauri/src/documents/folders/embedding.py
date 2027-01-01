"""Offline Qwen3-VL-Embedding-2B worker. Only stdin/stdout, no HTTP server."""
import base64
import hashlib
import io
import json
import sys
from pathlib import Path


def offline(event, args):
    if event in ("socket.connect", "socket.getaddrinfo", "socket.bind"):
        raise PermissionError("Local inference only")


sys.addaudithook(offline)
import av
import numpy as np
import pillow_heif
import torch
from PIL import Image, ImageOps
from transformers import Qwen3VLForConditionalGeneration, Qwen3VLProcessor

pillow_heif.register_heif_opener()
root = Path("qwen")
# Official 9f2f7e710d6d81056aa5c0a4f04764fec6bb7bda, safetensors only.
with (root / "model.safetensors").open("rb") as weights:
    if hashlib.file_digest(weights, "sha256").hexdigest() != (
        "c73fa9caeddeb3ff831d46c085a7a5708343248ca777e90f2d486964464509c1"
    ):
        raise ValueError("Unexpected weights")

device = "cpu"
if torch.cuda.is_available():
    device = "cuda"
elif torch.backends.mps.is_available():
    device = "mps"
dtype = torch.float32 if device == "cpu" else torch.bfloat16
if device == "cuda" and not torch.cuda.is_bf16_supported():
    dtype = torch.float16

processor = Qwen3VLProcessor.from_pretrained(root, local_files_only=True, use_fast=True)
wrapper, status = Qwen3VLForConditionalGeneration.from_pretrained(
    root, local_files_only=True, use_safetensors=True, dtype=dtype,
    attn_implementation="sdpa", output_loading_info=True,
)
if any(status.values()):
    raise ValueError("Incomplete embedding model")
model = wrapper.model.eval().to(device)
del wrapper


def decode(data):
    return io.BytesIO(base64.b64decode(data, validate=True))


def picture(data, preview=False):
    formats = ("JPEG",) if preview else ("JPEG", "PNG", "WEBP", "HEIF", "TIFF", "BMP", "GIF")
    with Image.open(decode(data), formats=formats) as image:
        if image.width * image.height > (1_048_576 if preview else 32_000_000):
            raise ValueError("Oversized image")
        image.thumbnail((896, 896))
        return ImageOps.exif_transpose(image).convert("RGB")


def video(data):
    # No manifests, external references, filenames or network protocols.
    with av.open(decode(data), format="mov", options={
        "enable_drefs": "0", "protocol_whitelist": "none",
    }) as container:
        stream = container.streams.video[0]
        if not stream.duration or stream.cctx.width * stream.cctx.height > 16_777_216:
            raise ValueError("Invalid video")
        duration = float(stream.duration * stream.time_base)
        if not 0 < duration <= 86400:
            raise ValueError("Invalid duration")
        count = min(12, max(1, int(np.ceil(duration / 3))))
        result = []
        for i in range(count):
            target = int(stream.duration * (i + 0.5) / count)
            container.seek(target, stream=stream, backward=True)
            for j, frame in enumerate(container.decode(stream)):
                if frame.pts is None or frame.pts >= target or j >= 120:
                    image = frame.to_image()
                    image.thumbnail((512, 512))
                    result.append(image)
                    break
        return result


def frames_input(frames):
    if not 1 <= len(frames) <= 12:
        raise ValueError("Missing video frames")
    # Qwen merges pairs in time, so pad an odd final frame.
    size = frames[0].size
    array = np.stack([np.asarray(frame.resize(size)) for frame in frames])
    indices = list(range(len(frames)))
    if len(frames) % 2:
        array = np.concatenate((array, array[-1:]))
        indices.append(indices[-1])
    return dict(videos=[array], do_sample_frames=False, video_metadata=[dict(
        total_num_frames=len(frames), fps=1/3, frames_indices=indices,
        duration=3 * len(frames),
    )])


@torch.inference_mode()
def encode(item):
    instruction = "Represent the user's input."
    kind, value = next(iter(item.items()))
    options = {}
    if kind in ("image", "preview"):
        options["images"] = [picture(value, kind == "preview")]
        content = {"type": "image"}
    elif kind in ("frames", "video"):
        frames = video(value) if kind == "video" else [picture(v, True) for v in value]
        for frame in frames:
            frame.thumbnail((512, 512))
        options = frames_input(frames)
        content = {"type": "video"}
    else:
        if kind == "query":
            instruction = "Given a search query, retrieve the most relevant file, document, image, screenshot, or video."
        # Document text must never introduce chat controls or media placeholders.
        content = {"type": "text", "text": value.replace("<|", "< |")}

    messages = [
        {"role": "system", "content": [{"type": "text", "text": instruction}]},
        {"role": "user", "content": [content]},
    ]
    prompt = processor.apply_chat_template(messages, tokenize=False, add_generation_prompt=True)
    inputs = processor(text=[prompt], return_tensors="pt", **options)
    if inputs["input_ids"].shape[1] > 4096:
        raise ValueError("Input too long")
    batch = {k: t.to(device=device, dtype=dtype if t.is_floating_point() else t.dtype)
             for k, t in inputs.items()}
    vector = model(**batch, use_cache=False).last_hidden_state[0, -1].float()
    normalized = torch.nn.functional.normalize(vector, dim=0).cpu()
    if normalized.shape != (2048,) or not torch.isfinite(normalized).all():
        raise ValueError("Invalid embedding")
    return (normalized * 32767).round().short().tolist()


def serve():
    for line in sys.stdin.buffer:
        try:
            print(json.dumps(encode(json.loads(line)), separators=(",", ":")), flush=True)
        except Exception:
            # Skip a malformed or unsupported item without echoing private data.
            print("null", flush=True)
        del line


serve()
