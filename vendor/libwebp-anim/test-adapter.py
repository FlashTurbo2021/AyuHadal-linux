#!/usr/bin/env python3
# Tests synthetic media only. Usage: python test-adapter.py /path/to/host/libhadal_webp.so
import ctypes as C
import pathlib, sys
p = pathlib.Path(__file__).with_name('synthetic-timing.webp')
source = p.read_bytes()
api = C.CDLL(sys.argv[1])
Info = api.hadal_webp_info; Info.argtypes=[C.c_void_p,C.c_size_t,C.POINTER(C.c_uint32),C.c_size_t]; Info.restype=C.c_int
Decode = api.hadal_webp_decode; Decode.argtypes=[C.c_void_p,C.c_size_t,C.POINTER(C.c_uint32),C.c_size_t,C.c_void_p,C.c_size_t,C.POINTER(C.c_uint32),C.c_size_t]; Decode.restype=C.c_int
meta = (C.c_uint32*4)()
assert Info(source,len(source),meta,4)==1
assert list(meta)==[4,4,3,2],list(meta)
w,h,count,loops=meta
size=w*h*count*4
pixels=(C.c_uint8*size)();times=(C.c_uint32*count)()
assert Decode(source,len(source),meta,4,pixels,size,times,count)==1
assert list(times)==[30,150,220],list(times)
# Real full canvases, each known premultiplied BGRA, not duplicated first frame.
framebytes=w*h*4
actual=[]
for i,expected in enumerate([(0,0,255,255),(0,128,0,128),(255,0,0,255)]):
    frame=bytes(pixels[i*framebytes:(i+1)*framebytes]); actual.append(tuple(frame[:4]))
    assert frame == bytes(expected)*(w*h),(i,actual[-1])
assert Decode(source,len(source),meta,4,pixels,size-1,times,count)==0
assert Info(source[:28],28,meta,4)==0
bad=(C.c_uint32*4)(4,4,2,2)
assert Decode(source,len(source),bad,4,pixels,size,times,count)==0
print('PASS: full composited 3 frames',actual,'timestamps',list(times),'loop count',loops,'reject truncated/mismatched output')
static = pathlib.Path(__file__).with_name('synthetic-still.webp').read_bytes()
assert Info(static,len(static),meta,4)==1 and list(meta)==[4,4,1,1]
p=(C.c_uint8*64)();t=(C.c_uint32*1)()
assert Decode(static,len(static),meta,4,p,64,t,1)==1 and list(t)==[0]
assert bytes(p)==bytes((120,60,30,128))*16
print('PASS: still WebP 4x4 premultiplied BGRA, one real frame; no WIC dependency')
