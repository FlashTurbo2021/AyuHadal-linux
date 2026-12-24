//! Independent offline publisher signature, verified with Windows CNG.
#[path="release_signature_data.rs"] mod data;
pub use data::{Manifest,MANIFEST,SIGNATURE,MAX_MANIFEST,SIG_BYTES};
use crate::{update_data::Release,update_winfile};
use windows_sys::{core::w,Win32::Security::Cryptography::*};
use std::ptr::{null,null_mut};
#[derive(Clone)]pub struct Signed{pub manifest:Vec<u8>,pub signature:Vec<u8>}
fn modulus()->Result<Vec<u8>,String>{
 let s=include_str!("../assets/release-public-modulus.txt").trim();
 if option_env!("HADAL_RELEASE_PUBLIC_MODULUS").or(option_env!("HADAL_RELEASE_RSA3072_MODULUS")).is_some_and(|m|!m.eq_ignore_ascii_case(s)){return Err("Публичный ключ сборки не соответствует закреплённому ключу Hadal.".into())}
 if s.len()!=768||!s.bytes().all(|b|b.is_ascii_hexdigit()){return Err("Нет корректного закреплённого публичного ключа.".into())}
 let b=(0..384).map(|i|u8::from_str_radix(&s[i*2..i*2+2],16).unwrap()).collect::<Vec<_>>();
 if b[0]&128==0||b[383]&1==0{return Err("Некорректный RSA-3072 modulus.".into())}Ok(b)
}
pub fn verify_with_modulus(modulus:&[u8],manifest:&[u8],signature:&[u8])->Result<Manifest,String>{
 let parsed=Manifest::parse(manifest).ok_or("Некорректный канонический манифест Hadal.")?;
 if modulus.len()!=384||signature.len()!=SIG_BYTES as usize{return Err("Нет корректной независимой подписи Hadal.".into())}
 let digest=update_winfile::sha256(&mut &manifest[..])?;
 let mut blob=Vec::with_capacity(411);for v in [0x31415352u32,3072,3,384,0,0]{blob.extend_from_slice(&v.to_le_bytes())}
 blob.extend([1,0,1]);blob.extend_from_slice(modulus);
 unsafe{let mut alg=null_mut();if BCryptOpenAlgorithmProvider(&mut alg,w!("RSA"),null(),0)<0{return Err("Не удалось открыть RSA.".into())}
 let mut key=null_mut();if BCryptImportKeyPair(alg,null_mut(),w!("RSAPUBLICBLOB"),&mut key,blob.as_ptr(),blob.len()as u32,0)<0{BCryptCloseAlgorithmProvider(alg,0);return Err("Не удалось загрузить публичный ключ.".into())}
 let padding=BCRYPT_PSS_PADDING_INFO{pszAlgId:w!("SHA256"),cbSalt:32};
 let status=BCryptVerifySignature(key,(&padding as *const BCRYPT_PSS_PADDING_INFO).cast(),digest.as_ptr(),32,signature.as_ptr(),signature.len()as u32,BCRYPT_PAD_PSS);
 BCryptDestroyKey(key);BCryptCloseAlgorithmProvider(alg,0);if status<0{return Err("Независимая подпись Hadal не прошла проверку. Файлы не изменены.".into())}}
 Ok(parsed)
}
impl Signed{
 pub fn check(&self,rel:&Release)->Result<Manifest,String>{let m=verify_with_modulus(&modulus()?,&self.manifest,&self.signature)?;if &m.release!=rel{return Err("Подписанный манифест не соответствует пакету.".into())}Ok(m)}
 pub fn release(&self)->Result<Release,String>{Ok(verify_with_modulus(&modulus()?,&self.manifest,&self.signature)?.release)}
}
pub fn local(dir:&std::path::Path)->Result<Signed,String>{
 use std::{io::Read,os::windows::fs::{OpenOptionsExt,MetadataExt}};
 use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ,FILE_FLAG_OPEN_REPARSE_POINT,FILE_ATTRIBUTE_REPARSE_POINT};
 let _dirs=update_winfile::lock_dirs(dir)?;
 let read=|name:&str,cap:u64|->Result<Vec<u8>,String>{let f=std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(dir.join(name)).map_err(|e|e.to_string())?;let m=f.metadata().map_err(|e|e.to_string())?;if !m.is_file()||m.file_attributes()&FILE_ATTRIBUTE_REPARSE_POINT!=0||m.len()>cap{return Err("Неверный локальный файл подписи.".into())}let mut b=Vec::new();f.take(cap+1).read_to_end(&mut b).map_err(|e|e.to_string())?;Ok(b)};
 Ok(Signed{manifest:read(MANIFEST,MAX_MANIFEST)?,signature:read(SIGNATURE,SIG_BYTES)?})
}
#[cfg(test)]mod tests{use super::*;#[test]fn independent_signature_fixture_and_tampering(){
 let s=include_str!("../fixtures/release-signature/public-modulus.txt").trim();let key=(0..384).map(|i|u8::from_str_radix(&s[2*i..2*i+2],16).unwrap()).collect::<Vec<_>>();let m=include_bytes!("../fixtures/release-signature/test.manifest");let sig=include_bytes!("../fixtures/release-signature/test.sig");assert!(verify_with_modulus(&key,m,sig).is_ok());let mut bad=m.to_vec();let pos=bad.windows(3).position(|p|p==b"123").unwrap();bad[pos]=b'2';assert!(verify_with_modulus(&key,&bad,sig).is_err());assert!(verify_with_modulus(&key,m,&[]).is_err());let mut broken=sig.to_vec();broken[0]^=1;assert!(verify_with_modulus(&key,m,&broken).is_err());
}}
