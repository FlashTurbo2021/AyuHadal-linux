#!/usr/bin/env python3
"""Actual gzip inflation and animated frame test against same native decoder.
Usage: python tools/test-rlottie.py /path/to/host/librlottie.so
The deterministic vector fixture is generated in project, no external art."""
import ctypes as C, gzip,struct,sys, pathlib
root=pathlib.Path(__file__).resolve().parents[1]
lib=C.CDLL(sys.argv[1])
lib.lottie_init()
lib.hadal_tgs_inflate.argtypes=[C.c_void_p,C.c_size_t,C.c_void_p,C.c_size_t,C.c_uint]
lib.hadal_tgs_inflate.restype=C.c_int
lib.lottie_animation_from_data.argtypes=[C.c_char_p,C.c_char_p,C.c_char_p]
lib.lottie_animation_from_data.restype=C.c_void_p
lib.lottie_animation_destroy.argtypes=[C.c_void_p]
lib.lottie_animation_get_totalframe.argtypes=[C.c_void_p]
lib.lottie_animation_get_totalframe.restype=C.c_size_t
lib.lottie_animation_get_framerate.argtypes=[C.c_void_p]
lib.lottie_animation_get_framerate.restype=C.c_double
lib.lottie_animation_render.argtypes=[C.c_void_p,C.c_size_t,C.c_void_p,C.c_size_t,C.c_size_t,C.c_size_t]
z=(root/'fixtures/tgs-moving-dot.tgs').read_bytes()
crc,size=struct.unpack('<II',z[-8:])
buf=C.create_string_buffer(size)
src=z[10:-8]
assert lib.hadal_tgs_inflate(src,len(src),buf,size,crc)==1
assert buf.raw==gzip.decompress(z)
assert lib.hadal_tgs_inflate(src,len(src),buf,size,crc^1)==0
assert lib.hadal_tgs_inflate(src,len(src),buf,size-1,crc)==0
assert lib.hadal_tgs_inflate(src+b'a',len(src)+1,buf,size,crc)==0
raw=gzip.decompress(z)
h=lib.lottie_animation_from_data(raw,b'fixture',b'')
assert h
try:
 n=lib.lottie_animation_get_totalframe(h)
 fr=lib.lottie_animation_get_framerate(h)
 print('native frames/rate',n,fr)
 assert 59<=n<=61 and fr==60
 def render(i):
  pixels=(C.c_uint32*(96*96))()
  lib.lottie_animation_render(h,i,pixels,96,96,96*4)
  alpha=[(p>>24)&255 for p in pixels]
  for p,a in zip(pixels,alpha):
   assert p&255<=a and (p>>8)&255<=a and (p>>16)&255<=a
  total=sum(alpha);assert total>0
  cx=sum((j%96)*a for j,a in enumerate(alpha))/total
  return bytes(pixels),cx
 start,x0=render(0);middle,x1=render(30);last,x2=render(min(n,60)-1)
 print('centroid x first/mid/last',x0,x1,x2)
 assert start!=last and x0+10<x1 and x1+10<x2
finally:
 lib.lottie_animation_destroy(h)
 lib.lottie_shutdown()
print('PASS: actual gzip CRC/bounds and 3 distinct spatially animated native frames')
