#!/usr/bin/env python3
"""Makes assets/dfn3.bin, the weights rust/src/dfnet.rs reads, from the DeepFilterNet 3 model.

    python -I tools/dfn_model.py rust/models/DeepFilterNet3_onnx.tar.gz assets/dfn3.bin

The file: magic (16 bytes), the number of weights and their checksum (u32 each), then the weights as
16-bit floats in the order of dfnet.rs, matrices by columns (all outputs of the first input, …).
No packages needed: the few parts of the ONNX format in use are read here.
"""
import struct
import sys
import tarfile
import zlib

MAGIC = b"WEYRD-DFN3-F16\x00\x01"


def varint(b, i):
    r = s = 0
    while True:
        c = b[i]
        i += 1
        r |= (c & 127) << s
        s += 7
        if c < 128:
            return r, i


def message(b):
    """A protobuf message: field number -> values."""
    i, out = 0, {}
    while i < len(b):
        k, i = varint(b, i)
        field, kind = k >> 3, k & 7
        if kind == 0:
            v, i = varint(b, i)
        else:
            if kind == 2:
                n, i = varint(b, i)
            else:
                n = {5: 4, 1: 8}[kind]
            v = b[i:i + n]
            i += n
        out.setdefault(field, []).append(v)
    return out


def tensor(b):
    m = message(b)
    dims = []
    for d in m.get(1, []):
        if isinstance(d, int):
            dims.append(d)
        else:
            i = 0
            while i < len(d):
                v, i = varint(d, i)
                dims.append(v)
    raw = m.get(9, [b""])[0]
    data = struct.unpack("<%df" % (len(raw) // 4), raw) if m[2][0] == 1 else None
    return m.get(8, [b""])[0].decode(), dims, data


class Net:
    def __init__(self, data):
        graph = message(message(data)[7][0])
        self.t, self.by, self.gru = {}, {}, []
        for b in graph.get(5, []):
            name, dims, v = tensor(b)
            self.t[name] = (dims, v)
        for b in graph[1]:
            m = message(b)
            op, ins, outs = m[4][0].decode(), [x.decode() for x in m.get(1, [])], [x.decode() for x in m[2]]
            if op == "Constant":
                a = message(m[5][0])
                if 5 in a:
                    _, dims, v = tensor(a[5][0])
                    self.t[outs[0]] = (dims, v)
            elif op == "GRU":
                self.gru.append(ins[1:4])
            self.by[outs[0]] = ins

    def get(self, name, dims):
        d, v = self.t[name]
        assert d == dims and len(v) == prod(dims), (name, d, dims)
        return v

    def inputs(self, node):
        """The weights of the layer that makes `node`."""
        return [n for n in self.by[node] if n in self.t]


def prod(d):
    r = 1
    for x in d:
        r *= x
    return r


def columns(v, rows, cols):
    return [v[r * cols + c] for c in range(cols) for r in range(rows)]


def main():
    src, dst = sys.argv[1:]
    with tarfile.open(src) as t:
        enc, erb, df = (Net(next(t.extractfile(m) for m in t.getmembers() if m.name.endswith("/" + n)).read()) for n in ("enc.onnx", "erb_dec.onnx", "df_dec.onnx"))
    out = []

    def conv(net, node, dims):
        """Weights by columns (inputs x taps, then outputs), then the bias if there is one."""
        names = net.inputs(node)
        out.extend(columns(net.get(names[0], dims), dims[0], prod(dims[1:])))
        if len(names) > 1:
            out.extend(net.get(names[1], [dims[0]]))

    def linear(net, name, dims):
        out.extend(net.get(name, dims))  # groups, inputs, outputs: by columns already

    def gru(net, i):
        w, r, b = net.gru[i]
        out.extend(columns(net.get(w, [1, 768, 256]), 768, 256))
        out.extend(columns(net.get(r, [1, 768, 256]), 768, 256))
        out.extend(net.get(b, [1, 1536]))

    dw, pw, one = [64, 1, 1, 3], [64, 64, 1, 1], [64, 1, 1, 1]
    # encoder
    conv(enc, "/erb_conv0/1/Conv_output_0", [64, 1, 3, 3])
    for a, b in (("/erb_conv1/0/Conv_output_0", "/erb_conv1/1/Conv_output_0"), ("/erb_conv2/Conv_output_0", "/erb_conv2/Conv_1_output_0"), ("/erb_conv3/0/Conv_output_0", "/erb_conv3/1/Conv_output_0")):
        conv(enc, a, dw)
        conv(enc, b, pw)
    conv(enc, "/df_conv0/1/Conv_output_0", [64, 1, 3, 3])
    conv(enc, "/df_conv0/2/Conv_output_0", pw)
    conv(enc, "/df_conv1/Conv_output_0", dw)
    conv(enc, "/df_conv1/Conv_1_output_0", pw)
    linear(enc, "df_fc_emb.0.weight", [32, 96, 16])
    linear(enc, "emb_gru.linear_in.0.weight", [16, 32, 16])
    gru(enc, 0)
    linear(enc, "emb_gru.linear_out.0.weight", [16, 16, 32])
    out.extend(enc.get(enc.inputs("/lsnr_fc/0/MatMul_output_0")[0], [512, 1]))
    out.extend(enc.get("lsnr_fc.0.bias", [1]))
    # gains of the bands
    linear(erb, "emb_gru.linear_in.0.weight", [16, 32, 16])
    gru(erb, 0)
    gru(erb, 1)
    linear(erb, "emb_gru.linear_out.0.weight", [16, 16, 32])
    for a, b, c in (
        ("/conv3p/0/Conv_output_0", "/convt3/Conv_output_0", "/convt3/Conv_1_output_0"),
        ("/conv2p/Conv_output_0", "/convt2/0/ConvTranspose_output_0", "/convt2/1/Conv_output_0"),
        ("/conv1p/Conv_output_0", "/convt1/ConvTranspose_output_0", "/convt1/Conv_output_0"),
    ):
        conv(erb, a, one)
        conv(erb, b, dw)
        conv(erb, c, pw)
    conv(erb, "/conv0p/Conv_output_0", one)
    last = erb.inputs("/conv0_out/0/Conv_output_0")
    out.extend(columns(erb.get(last[0], [1, 64, 1, 3]), 64, 3))
    out.extend(erb.get(last[1], [1]))
    # deep filter
    linear(df, "df_gru.linear_in.0.weight", [8, 64, 32])
    gru(df, 0)
    gru(df, 1)
    linear(df, "df_skip.weight", [16, 32, 16])
    linear(df, "df_out.0.weight", [16, 16, 60])
    # out, input, frame -> out, frame, input: a row is what one output takes from one frame
    p = df.get("df_convp.1.weight", [10, 32, 5, 1])
    out.extend(p[(o * 32 + i) * 5 + t] for o in range(10) for t in range(5) for i in range(32))
    out.extend(df.get("onnx::Conv_268", [10, 10, 1, 1]))
    out.extend(df.get("onnx::Conv_269", [10]))

    data = struct.pack("<%de" % len(out), *out)
    with open(dst, "wb") as f:
        f.write(MAGIC + struct.pack("<II", len(out), zlib.adler32(data)) + data)
    print(len(out), "weights, largest", max(map(abs, out)))


main()
