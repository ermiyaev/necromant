"""Cut the background out of an image with ComfyUI's BiRefNet node.

    python matte.py <in.png> <out.png>

ComfyUI must run on 127.0.0.1:8188 (started by the photo-lab skill).
"""
from __future__ import annotations

import json
import shutil
import sys
import time
import urllib.request
import uuid
from pathlib import Path

COMFY = "http://127.0.0.1:8188"
COMFY_DIR = Path(r"D:\AI\ComfyUI")


def api(path, data=None, timeout=300):
    body = json.dumps(data).encode() if data is not None else None
    headers = {"Content-Type": "application/json"} if body else {}
    req = urllib.request.Request(COMFY + path, data=body, headers=headers)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
    except urllib.error.HTTPError as exc:
        raise SystemExit(f"{path} -> {exc.code}: {exc.read().decode('utf-8', 'replace')}")
    return json.loads(raw) if raw else {}


def main(src: Path, dst: Path) -> None:
    name = f"matte_{uuid.uuid4().hex[:8]}.png"
    shutil.copyfile(src, COMFY_DIR / "input" / name)

    workflow = {
        "1": {"class_type": "LoadImage", "inputs": {"image": name}},
        "2": {"class_type": "LoadBackgroundRemovalModel",
              "inputs": {"bg_removal_name": "birefnet.safetensors"}},
        "3": {"class_type": "RemoveBackground",
              "inputs": {"bg_removal_model": ["2", 0], "image": ["1", 0]}},
        "4": {"class_type": "InvertMask",
              "inputs": {"mask": ["3", 0]}},
        "5": {"class_type": "JoinImageWithAlpha",
              "inputs": {"image": ["1", 0], "alpha": ["4", 0]}},
        "6": {"class_type": "SaveImage",
              "inputs": {"images": ["5", 0], "filename_prefix": "matte_out"}},
    }
    pid = api("/prompt", {"prompt": workflow, "client_id": "matte"})["prompt_id"]
    print("[matte] queued", pid)
    while True:
        hist = api(f"/history/{pid}")
        if pid in hist:
            entry = hist[pid]
            status = entry.get("status", {})
            if status.get("status_str") == "error" or not entry.get("outputs"):
                raise SystemExit(f"matte failed: {status}")
            break
        time.sleep(0.5)

    saved = entry["outputs"]["6"]["images"][0]
    out = COMFY_DIR / "output" / saved.get("subfolder", "") / saved["filename"]
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(out, dst)
    print("[matte] wrote", dst)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]))
