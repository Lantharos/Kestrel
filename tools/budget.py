#!/usr/bin/env python3
import argparse
import json
from pathlib import Path

parser = argparse.ArgumentParser(description="Check Kestrel frame timings against each output's refresh period")
parser.add_argument("profile", type=Path)
parser.add_argument("--gpu-mib", type=float, required=True, help="Peak compositor Vulkan allocation budget")
parser.add_argument("--min-frames", type=int, default=60)
parser.add_argument("--max-submissions", type=int)
parser.add_argument("--require-input", action="store_true")
args = parser.parse_args()
report = json.loads(args.profile.read_text())
failures = []


def check(label, value, budget, unit):
    print(f"{label} {value:.2f} / {budget:.2f} {unit}")
    if value > budget:
        failures.append(label)


check("Peak allocations", report["peak_allocated_bytes"] / (1 << 20), args.gpu_mib, "MiB")
if args.max_submissions is not None:
    check("GPU submissions", report["gpu_submissions"], args.max_submissions, "submissions")
if not report["outputs"]:
    failures.append("No frames dispatched")
for output in report["outputs"]:
    rate = output["refresh_millihz"] / 1000
    name = f'Output {output["key"]} at {rate:g} Hz'
    if not rate:
        failures.append(f"{name} has no refresh rate")
        continue
    frame = output["frame_us"]
    if not frame or frame["samples"] < args.min_frames:
        failures.append(f"{name} needs at least {args.min_frames} completed frames")
        continue
    for metric, periods in (("render", 1), ("frame", 2), ("input", 3)):
        times = output[f"{metric}_us"]
        if times:
            check(f"{name} {metric} p95", times["p95"] / 1000, periods * 1000 / rate, "ms")
        elif metric == "input" and args.require_input:
            failures.append(f"{name} received no input samples")
if failures:
    raise SystemExit("Outside budget\n" + "\n".join(failures))
