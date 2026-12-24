#!/usr/bin/env python3
"""Makes core/data/ocr from the official models of PaddleOCR (Apache-2.0), PP-OCRv6 tiny.

Not needed to build: the results are in the repository. It needs `pip install onnx pyyaml` and the network.

It changes the originals in two ways:
- The reader only keeps the Latin letters and the usual signs, 358 of 6905. The others are most of its size.
- The weights are saved in 8 bits, with a factor for each channel, and become decimal again when the model loads.
"""

import hashlib
import io
import pathlib
import urllib.request

import numpy as np
import onnx
import yaml
from onnx import TensorProto, helper, numpy_helper

SOURCE = "https://huggingface.co/PaddlePaddle/{}/resolve/{}/{}"
FINDER = ("PP-OCRv6_tiny_det_onnx", "2ba1506c0380b8f0b03dd142459aac66d4421f6c")
READER = ("PP-OCRv6_tiny_rec_onnx", "2612ab37152ae0a677521bae4e1e3d4fb4cf7c30")
SIGNS = "‐‑–—―‘’‚“”„†‡•…‰′″‹›€₡₲₿™←↑→↓↔⇒−√∞≈≠≤≥■□▪▲►▼◄●○★☆✓✔✗✘"
OUT = pathlib.Path(__file__).resolve().parent.parent / "core/data/ocr"


def fetch(model, name, digest):
    request = urllib.request.Request(SOURCE.format(*model, name), headers={"User-Agent": "generic-client"})
    data = urllib.request.urlopen(request, timeout=60).read()
    if hashlib.sha256(data).hexdigest() != digest:
        raise SystemExit(f"{model[0]}/{name} is not the expected file")
    return data


def constants(model):
    graph = model.graph
    found = {tensor.name: tensor for tensor in graph.initializer}
    found |= {node.output[0]: node.attribute[0].t for node in graph.node if node.op_type == "Constant"}
    return found


def keep_letters(model, letters):
    """Leaves in the last layer only the classes that are used. Returns their letters."""
    known = constants(model)
    graph = model.graph
    # The first class is "nothing", and the last one is the space.
    classes = ["\0", *letters, " "]
    kept = [at for at, letter in enumerate(classes) if at == 0 or (len(letter) == 1 and (ord(letter) < 0x180 or letter in SIGNS))]
    maker = {output: node for node in graph.node for output in node.output}
    node = maker[graph.output[0].name]
    while True:
        for at, name in enumerate(node.input):
            source = name
            while source in maker and maker[source].op_type == "Identity":
                source = maker[source].input[0]
            if source in known:
                values = numpy_helper.to_array(known[source])
                if values.shape and values.shape[-1] == len(classes):
                    tensor = numpy_helper.from_array(values[..., kept].copy(), source + "_latin")
                    graph.initializer.append(tensor)
                    node.input[at] = tensor.name
        if node.op_type == "MatMul":
            return "".join(classes[at] for at in kept[1:])
        node = maker[node.input[0]]


def shrink(model):
    known = constants(model)
    graph = model.graph
    outputs = {output.name for output in graph.output}
    alias = {}
    for node in graph.node:
        if node.op_type == "Identity":
            alias[node.output[0]] = alias.get(node.input[0], node.input[0])
    nodes = [node for node in graph.node if not (node.op_type == "Identity" and node.output[0] not in outputs)]
    for node in nodes:
        for at, name in enumerate(node.input):
            node.input[at] = alias.get(name, name)
    used = {name for node in nodes for name in node.input}
    tensors, expanders = [], []
    for name, tensor in known.items():
        if name not in used:
            continue
        values = numpy_helper.to_array(tensor)
        if values.dtype == np.float32 and values.size >= 256 and values.ndim >= 2:
            channel = values.ndim - 1 if values.ndim == 2 else 0
            others = tuple(axis for axis in range(values.ndim) if axis != channel)
            factor = np.abs(values).max(axis=others, keepdims=True) / 127
            factor[factor == 0] = 1
            small = np.clip(np.rint(values / factor), -127, 127).astype(np.int8)
            tensors += [numpy_helper.from_array(small, name + "_q"), numpy_helper.from_array(factor.astype(np.float32), name + "_s")]
            expanders += [helper.make_node("Cast", [name + "_q"], [name + "_c"], to=TensorProto.FLOAT), helper.make_node("Mul", [name + "_c", name + "_s"], [name])]
        else:
            tensors.append(numpy_helper.from_array(values, name))
    nodes = expanders + [node for node in nodes if node.op_type != "Constant"]
    del graph.node[:], graph.initializer[:], graph.value_info[:], model.metadata_props[:]
    graph.node.extend(nodes)
    graph.initializer.extend(tensors)
    # The names of the parts take almost as much as some of them.
    fixed = {value.name for value in graph.input} | outputs | {""}
    names = {}

    def short(name):
        return name if name in fixed else names.setdefault(name, format(len(names), "x"))

    for node in graph.node:
        node.name = node.doc_string = ""
        node.input[:] = [short(name) for name in node.input]
        node.output[:] = [short(name) for name in node.output]
    for tensor in graph.initializer:
        tensor.name = short(tensor.name)
    onnx.checker.check_model(model)


def main():
    finder = onnx.load(io.BytesIO(fetch(FINDER, "inference.onnx", "193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8")))
    reader = onnx.load(io.BytesIO(fetch(READER, "inference.onnx", "9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6")))
    settings = yaml.safe_load(fetch(READER, "inference.yml", "66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1"))
    letters = keep_letters(reader, [str(letter) for letter in settings["PostProcess"]["character_dict"]])
    for model, name in ((finder, "finder.onnx"), (reader, "reader.onnx")):
        shrink(model)
        onnx.save(model, OUT / name)
        print(name, (OUT / name).stat().st_size)
    (OUT / "letters.txt").write_text(letters, encoding="utf-8")
    print(len(letters), "letters")


if __name__ == "__main__":
    main()
