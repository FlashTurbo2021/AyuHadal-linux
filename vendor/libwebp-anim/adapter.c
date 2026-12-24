/* Hadal: bounded, fully composited WebP animation decoding. Only bundled
 * libwebp APIs; no network, file paths, metadata export or external codecs. */
#include <stddef.h>
#include <stdint.h>
#include <string.h>
#include "src/webp/demux.h"
#if defined(_WIN32)
#define API __declspec(dllexport)
#else
#define API __attribute__((visibility("default")))
#endif
#define MAX_FILE (16u * 1024u * 1024u)
#define MAX_EDGE 2048u
#define MAX_STATIC_EDGE 8192u
#define MAX_FRAMES 600u
#define MAX_PIXELS 24000000ull
#define MAX_DURATION_MS 86400000ull

/* meta = width, height, frame count, loop count. Validate before allocating
 * WebPAnimDecoder's full canvas; frame timestamps must fit signed 32 bits. */
API int hadal_webp_info(const uint8_t* src,size_t len,uint32_t* meta,size_t meta_count) {
  if (!src || !meta || meta_count!=4 || len<30 || len>MAX_FILE) return 0;
  WebPData data={src,len};
  WebPDemuxer* demux=WebPDemux(&data);
  if (!demux) return 0;
  const uint32_t flags=WebPDemuxGetI(demux,WEBP_FF_FORMAT_FLAGS);
  const uint32_t w=WebPDemuxGetI(demux,WEBP_FF_CANVAS_WIDTH);
  const uint32_t h=WebPDemuxGetI(demux,WEBP_FF_CANVAS_HEIGHT);
  const uint32_t n=WebPDemuxGetI(demux,WEBP_FF_FRAME_COUNT);
  const uint32_t loops=WebPDemuxGetI(demux,WEBP_FF_LOOP_COUNT);
  int result=0;
  const int animated=(flags & ANIMATION_FLAG)!=0;
  const uint32_t edge=animated?MAX_EDGE:MAX_STATIC_EDGE;
  if (!w || !h || w>edge || h>edge || !n || n>MAX_FRAMES || (!animated && n!=1) ||
      (uint64_t)w*h*n>MAX_PIXELS) goto done;
  WebPIterator it;
  if (!WebPDemuxGetFrame(demux,1,&it)) goto done;
  uint32_t seen=0;uint64_t duration=0;int valid=1;
  do {
    if (!it.complete || it.duration<0 || it.width<=0 || it.height<=0 || it.x_offset<0 || it.y_offset<0 ||
        (uint64_t)it.x_offset+it.width>w || (uint64_t)it.y_offset+it.height>h || ++seen>n) {valid=0;break;}
    duration+=(uint32_t)it.duration;
    if(duration>MAX_DURATION_MS){valid=0;break;}
  }while(WebPDemuxNextFrame(&it));
  WebPDemuxReleaseIterator(&it);
  if(!valid || seen!=n) goto done;
  meta[0]=w;meta[1]=h;meta[2]=n;meta[3]=loops;
  result=1;
done:
  WebPDemuxDelete(demux);
  return result;
}

/* Exact-size caller-owned buffer. Each decoded canvas is premultiplied BGRA
 * (MODE_bgrA) and timestamps are cumulative end times from libwebp itself. */
API int hadal_webp_decode(const uint8_t* src,size_t len,const uint32_t* meta,size_t meta_count,uint8_t* pixels,size_t pixel_bytes,uint32_t* ends,size_t ends_count) {
  uint32_t actual[4];
  if (!meta || meta_count!=4 || !pixels || !ends || !hadal_webp_info(src,len,actual,4) || memcmp(meta,actual,sizeof(actual))!=0) return 0;
  const uint32_t n=meta[2];
  const size_t frame_bytes=(size_t)meta[0]*meta[1]*4u;
  if (pixel_bytes!=frame_bytes*n || ends_count!=n) return 0;
  WebPData data={src,len};WebPAnimDecoderOptions options;
  if (!WebPAnimDecoderOptionsInit(&options)) return 0;
  options.color_mode=MODE_bgrA;options.use_threads=0;
  WebPAnimDecoder* decoder=WebPAnimDecoderNew(&data,&options);
  if(!decoder) return 0;
  int result=0;WebPAnimInfo info;
  if (!WebPAnimDecoderGetInfo(decoder,&info) || info.canvas_width!=meta[0] || info.canvas_height!=meta[1] ||
      info.frame_count!=n || info.loop_count!=meta[3]) goto done;
  int previous=0;
  for(uint32_t i=0;i<n;++i){
    uint8_t* rgba=NULL;int timestamp=0;
    if(!WebPAnimDecoderHasMoreFrames(decoder) || !WebPAnimDecoderGetNext(decoder,&rgba,&timestamp) || !rgba ||
      timestamp<previous || (uint64_t)timestamp>MAX_DURATION_MS) goto done;
    memcpy(pixels+(size_t)i*frame_bytes,rgba,frame_bytes);
    ends[i]=(uint32_t)timestamp;previous=timestamp;
  }
  if(WebPAnimDecoderHasMoreFrames(decoder)) goto done;
  result=1;
done:
  WebPAnimDecoderDelete(decoder);
  return result;
}
