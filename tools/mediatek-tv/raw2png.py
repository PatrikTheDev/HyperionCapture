# Decode capgrab raw dumps to PNG. usage: raw2png.py in.raw out.png W H fmt
# fmt: rgba bgra argb abgr (4 B/px), yuyv uyvy rgb565 (2 B/px),
#      rgb10  (outFormat=64, ARGB2101010 at a tone-mapped capPoint such as 10)
#      hdr10  (outFormat=64 at capPoint=0: Cr|Y|Cb 10-bit, limited range, BT.2020, PQ;
#              decoded to nits and tone-mapped to sRGB for viewing)
import sys, zlib, struct
src, dst, W, H, fmt = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5]
d = open(src, 'rb').read()
def clamp(x): return 0 if x < 0 else 255 if x > 255 else int(x)
M1, M2, C1, C2, C3 = 2610/16384, 2523/4096*128, 3424/4096, 2413/4096*32, 2392/4096*32
def pq_nits(e):
    e = min(max(e, 0.0), 1.0); p = e ** (1/M2)
    return 10000 * (max(p - C1, 0) / (C2 - C3*p)) ** (1/M1)
def srgb8(x):
    x = min(max(x, 0.0), 1.0)
    return int(255 * (12.92*x if x < 0.0031308 else 1.055*x**(1/2.4) - 0.055) + .5)
def hdr10_px(v):
    Y, Cr, Cb = (v >> 10) & 1023, (v >> 20) & 1023, v & 1023
    y, cb, cr = (Y-64)/876, (Cb-512)/896, (Cr-512)/896
    r, g, b = (pq_nits(c) for c in (y + 1.4746*cr, y - 0.16455*cb - 0.57135*cr, y + 1.8814*cb))
    R, G, B = 1.6605*r - 0.5876*g - 0.0728*b, -0.1246*r + 1.1329*g - 0.0083*b, -0.0182*r - 0.1006*g + 1.1187*b
    return bytes(srgb8((c/203) / (1 + c/1000)) for c in (R, G, B))  # 203-nit reference white
rows = []
for y in range(H):
    row = bytearray()
    for x in range(W):
        if fmt in ('rgb10', 'hdr10'):
            v = struct.unpack_from('<I', d, (y*W + x)*4)[0]
            row += hdr10_px(v) if fmt == 'hdr10' else bytes(((v>>22)&255, (v>>12)&255, (v>>2)&255))
        elif fmt in ('rgba','bgra','argb','abgr'):
            o = (y*W + x)*4; p = d[o:o+4]
            m = {'rgba':(0,1,2),'bgra':(2,1,0),'argb':(1,2,3),'abgr':(3,2,1)}[fmt]
            row += bytes((p[m[0]], p[m[1]], p[m[2]]))
        elif fmt == 'rgb565':
            o = (y*W + x)*2; v = d[o] | d[o+1] << 8
            row += bytes(((v>>11&31)*255//31, (v>>5&63)*255//63, (v&31)*255//31))
        else:
            o = (y*W + (x & ~1))*2; q = d[o:o+4]
            if fmt == 'yuyv': Y = q[0] if x % 2 == 0 else q[2]; U, V = q[1], q[3]
            else: Y = q[1] if x % 2 == 0 else q[3]; U, V = q[0], q[2]
            c, e, f = Y-16, U-128, V-128
            row += bytes((clamp(1.164*c+1.596*f), clamp(1.164*c-0.392*e-0.813*f), clamp(1.164*c+2.017*e)))
    rows.append(b'\x00' + bytes(row))
raw = b''.join(rows)
def chunk(t, b): return struct.pack('>I', len(b)) + t + b + struct.pack('>I', zlib.crc32(t + b) & 0xffffffff)
png = b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', W, H, 8, 2, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(raw)) + chunk(b'IEND', b'')
open(dst, 'wb').write(png)
