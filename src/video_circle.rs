//! Media Foundation post-process for Telegram video notes. Decode each camera
//! frame to RGB32, permanently black out pixels beyond an inset circle, then
//! encode H.264 and mux the original AAC audio. No external executable.
use crate::mf_lazy::{MFStartup,MFShutdown,MFCreateAttributes,MFCreateSourceReaderFromURL,MFCreateMediaType,MFCreateSinkWriterFromURL,MFCreateMemoryBuffer,MFCreateSample};
use std::time::{Duration,Instant};
use windows::{core::HSTRING,Win32::Media::MediaFoundation::*};
fn error(e:windows::core::Error)->String {format!("Media Foundation {}",e.code())}
struct Mf;
impl Drop for Mf {fn drop(&mut self){unsafe{let _=MFShutdown();}}}
/// Mask a square RGB32 frame. Padding is zeroed as well. Inset avoids detail
/// bleeding at the visible border after color conversion and H.264 filtering.
fn mask_pixels(bytes:&mut[u8],side:usize,stride:usize)->bool{
    if !(1..=640).contains(&side)||stride<side*4||stride.checked_mul(side).is_none_or(|n|n>bytes.len()){return false}
    let radius=(side as i64-4).max(0);
    for (y,row) in bytes[..stride*side].chunks_exact_mut(stride).enumerate(){
        let dy=2*y as i64+1-side as i64;
        for (x,pixel) in row[..side*4].chunks_exact_mut(4).enumerate(){
            let dx=2*x as i64+1-side as i64;
            if dx*dx+dy*dy>radius*radius{pixel.fill(0);}
        }
        row[side*4..].fill(0);
    }
    bytes[stride*side..].fill(0);true
}
fn crop_rgb32(source:&[u8],w:usize,h:usize,stride:usize,side:usize,out:&mut[u8])->bool{
    if side==0||side>w.min(h)||stride<w*4||stride.checked_mul(h).is_none_or(|n|n>source.len())||
        side.checked_mul(side).and_then(|n|n.checked_mul(4)).is_none_or(|n|n>out.len()){return false}
    let x=(w-side)/2;let y=(h-side)/2;
    for row in 0..side{
        let at=(y+row)*stride+x*4;
        out[row*side*4..(row+1)*side*4].copy_from_slice(&source[at..at+side*4]);
    }
    mask_pixels(out,side,side*4)
}
pub fn mask(input:&str,output:&str,mut cancelled:impl FnMut()->bool)->Result<bool,String>{
    if !crate::prerequisites::media_ready(){return Err("Для видеосообщений нужен Windows Media Feature Pack (Windows N/KN).".into())}
    unsafe{MFStartup(MF_VERSION,MFSTARTUP_FULL).map_err(error)?;}
    let _mf=Mf;
    unsafe{
        let mut attrs=None;
        MFCreateAttributes(&mut attrs,2).map_err(error)?;
        let attrs=attrs.ok_or("Нет атрибутов MF.")?;
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,1).map_err(error)?;
        let reader=MFCreateSourceReaderFromURL(&HSTRING::from(input),&attrs).map_err(error)?;
        let vs=MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;let aus=MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32,false).map_err(error)?;
        reader.SetStreamSelection(vs,true).map_err(error)?;
        reader.SetStreamSelection(aus,true).map_err(error)?;
        let rgb=MFCreateMediaType().map_err(error)?;
        rgb.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video).map_err(error)?;
        rgb.SetGUID(&MF_MT_SUBTYPE,&MFVideoFormat_RGB32).map_err(error)?;
        reader.SetCurrentMediaType(vs,None,&rgb).map_err(error)?;
        let current=reader.GetCurrentMediaType(vs).map_err(error)?;
        let frame=current.GetUINT64(&MF_MT_FRAME_SIZE).map_err(error)?;
        let width=(frame>>32) as usize;let height=(frame&0xffffffff) as usize;
        if !(8..=1280).contains(&width)||!(8..=1280).contains(&height){return Err("Ожидался кадр не более 1280 px.".into())}
        let side=(width.min(height).min(640))/2*2;
        let signed_stride=current.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v|v as i32).unwrap_or(-(width as i32*4));
        let stride=signed_stride.unsigned_abs() as usize;
        if stride<width*4||stride>width*4+65536{return Err("Некорректный stride кадра.".into())}
        let rate=current.GetUINT64(&MF_MT_FRAME_RATE).ok().filter(|v|v>>32>0&&(*v as u32)>0).unwrap_or((30u64<<32)|1);
        let audio=reader.GetNativeMediaType(aus,0).map_err(error)?;
        if audio.GetGUID(&MF_MT_SUBTYPE).map_err(error)?!=MFAudioFormat_AAC{return Err("Ожидалась исходная AAC-дорожка.".into())}
        reader.SetCurrentMediaType(aus,None,&audio).map_err(error)?;
        let writer=MFCreateSinkWriterFromURL(&HSTRING::from(output),None::<&IMFByteStream>,None::<&IMFAttributes>).map_err(error)?;
        let h264=MFCreateMediaType().map_err(error)?;
        h264.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video).map_err(error)?;
        h264.SetGUID(&MF_MT_SUBTYPE,&MFVideoFormat_H264).map_err(error)?;
        h264.SetUINT32(&MF_MT_AVG_BITRATE,1_000_000).map_err(error)?;
        h264.SetUINT32(&MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive.0 as u32).map_err(error)?;
        let square=((side as u64)<<32)|side as u64;
        h264.SetUINT64(&MF_MT_FRAME_SIZE,square).map_err(error)?;
        h264.SetUINT64(&MF_MT_FRAME_RATE,rate).map_err(error)?;
        h264.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO,(1u64<<32)|1).map_err(error)?;
        let video_out=writer.AddStream(&h264).map_err(error)?;
        let input_type=MFCreateMediaType().map_err(error)?;
        input_type.SetGUID(&MF_MT_MAJOR_TYPE,&MFMediaType_Video).map_err(error)?;
        input_type.SetGUID(&MF_MT_SUBTYPE,&MFVideoFormat_RGB32).map_err(error)?;
        input_type.SetUINT32(&MF_MT_INTERLACE_MODE,MFVideoInterlace_Progressive.0 as u32).map_err(error)?;
        input_type.SetUINT64(&MF_MT_FRAME_SIZE,square).map_err(error)?;
        input_type.SetUINT64(&MF_MT_FRAME_RATE,rate).map_err(error)?;
        input_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO,(1u64<<32)|1).map_err(error)?;
        let out_stride=(side as i32*4)*if signed_stride<0{-1}else{1};
        input_type.SetUINT32(&MF_MT_DEFAULT_STRIDE,out_stride as u32).map_err(error)?;
        input_type.SetUINT32(&MF_MT_FIXED_SIZE_SAMPLES,1).map_err(error)?;
        input_type.SetUINT32(&MF_MT_SAMPLE_SIZE,(side*side*4) as u32).map_err(error)?;
        input_type.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT,1).map_err(error)?;
        writer.SetInputMediaType(video_out,&input_type,None::<&IMFAttributes>).map_err(error)?;
        let audio_out=writer.AddStream(&audio).map_err(error)?;
        writer.SetInputMediaType(audio_out,&audio,None::<&IMFAttributes>).map_err(error)?;
        writer.BeginWriting().map_err(error)?;
        let deadline=Instant::now()+Duration::from_secs(120);
        let mut video_frames=0usize;let mut audio_frames=0usize;
        let mut video_done=false;let mut audio_done=false;
        for _ in 0..20000{
            if cancelled(){return Ok(false)}
            if Instant::now()>=deadline{return Err("Истекло время обработки видео.".into())}
            let (mut stream,mut flags,mut time,mut sample)=(0u32,0u32,0i64,None);
            reader.ReadSample(MF_SOURCE_READER_ANY_STREAM.0 as u32,0,Some(&mut stream),Some(&mut flags),Some(&mut time),Some(&mut sample)).map_err(error)?;
            if flags&MF_SOURCE_READERF_ERROR.0 as u32!=0{return Err("Ошибка декодирования кадра.".into())}
            let kind=reader.GetCurrentMediaType(stream).map_err(error)?.GetGUID(&MF_MT_MAJOR_TYPE).map_err(error)?;
            let video=kind==MFMediaType_Video;
            if !video&&kind!=MFMediaType_Audio{return Err("Неожиданный поток MP4.".into())}
            if flags&MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32!=0{
                let ty=reader.GetCurrentMediaType(stream).map_err(error)?;
                let valid=if video{ty.GetGUID(&MF_MT_SUBTYPE).map_err(error)?==MFVideoFormat_RGB32&&
                    ty.GetUINT64(&MF_MT_FRAME_SIZE).map_err(error)?==frame&&
                    ty.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v|(v as i32).unsigned_abs() as usize).unwrap_or(width*4)==stride}
                    else{ty.GetGUID(&MF_MT_SUBTYPE).map_err(error)?==MFAudioFormat_AAC};
                if !valid{return Err("Медиаформат изменился во время записи.".into())}
            }
            if flags&MF_SOURCE_READERF_ENDOFSTREAM.0 as u32!=0{
                if video{video_done=true}else{audio_done=true}
                if video_done&&audio_done{break}
                reader.SetStreamSelection(stream,false).map_err(error)?;continue
            }
            let target=if video{video_out}else{audio_out};
            if flags&MF_SOURCE_READERF_STREAMTICK.0 as u32!=0{
                writer.SendStreamTick(target,time.max(0)).map_err(error)?;
            }
            let Some(sample)=sample else{continue};
            let sample=if video{
                let b=sample.ConvertToContiguousBuffer().map_err(error)?;
                let dest=MFCreateMemoryBuffer((side*side*4) as u32).map_err(error)?;
                let (mut data,mut len)=(std::ptr::null_mut(),0u32);
                b.Lock(&mut data,None,Some(&mut len)).map_err(error)?;
                let (mut out,mut max)=(std::ptr::null_mut(),0u32);
                if let Err(e)=dest.Lock(&mut out,Some(&mut max),None){let _=b.Unlock();return Err(error(e))}
                let okay=if !data.is_null()&&!out.is_null()&&len<=64*1024*1024&&max>=(side*side*4) as u32{
                    let bytes=std::slice::from_raw_parts(data,len as usize);
                    let dst=std::slice::from_raw_parts_mut(out,(side*side*4) as usize);
                    crop_rgb32(bytes,width,height,stride,side,dst)
                }else{false};
                let a=dest.Unlock();let bresult=b.Unlock();a.map_err(error)?;bresult.map_err(error)?;
                if !okay{return Err("Не удалось закрыть пиксели вне круга.".into())}
                dest.SetCurrentLength((side*side*4) as u32).map_err(error)?;
                let output_sample=MFCreateSample().map_err(error)?;
                output_sample.AddBuffer(&dest).map_err(error)?;
                if let Ok(dur)=sample.GetSampleDuration(){output_sample.SetSampleDuration(dur.max(1)).map_err(error)?;}
                else{let nominal=(10_000_000u64*(rate as u32 as u64)/(rate>>32)).max(1);output_sample.SetSampleDuration(nominal as i64).map_err(error)?;}
                video_frames+=1;output_sample
            }else{audio_frames+=1;sample};
            sample.SetSampleTime(time.max(0)).map_err(error)?;
            writer.WriteSample(target,&sample).map_err(error)?;
        }
        if !(video_done&&audio_done&&video_frames>0&&audio_frames>0){return Err("Видео/звук не полностью обработаны.".into())}
        writer.Finalize().map_err(error)?;
        Ok(true)
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]fn central_crop_does_not_retain_side_pixels(){
        let mut src=vec![0xff;12*8*4];
        for row in src.chunks_exact_mut(48){row[..8].fill(7);row[40..].fill(7);}
        let mut out=vec![0;8*8*4];
        assert!(crop_rgb32(&src,12,8,48,8,&mut out));
        assert!(!out.contains(&7));
        assert!(out.contains(&255));
        assert_eq!(&out[..4],&[0;4]);
    }
    #[test]fn black_corners_and_padding(){
        let mut bytes=vec![0xff;40*8];
        assert!(mask_pixels(&mut bytes,8,40));
        assert_eq!(&bytes[..4],&[0;4]);
        assert_eq!(&bytes[4*40+4*4..4*40+5*4],&[255;4]);
        assert_eq!(&bytes[32..40],&[0;8]);
        assert!(!mask_pixels(&mut bytes,640,8));
    }
}
