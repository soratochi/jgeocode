use jgeocode_core::Dict;
use serde_json::{Value, json};
use std::{env, fs, path::Path};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    match args.as_slice(){
 [cmd,src,out] if cmd=="build"=>{
 let mut result=jgeocode_builder::build(src)?;
 Dict::open_verified(&result.bytes)?;
 let path=Path::new(out);
 if path.extension().and_then(|x|x.to_str())!=Some("jagc"){return Err("expected .jagc output".into())}
 result.audit["smoke"]=json!({"verified":true,"forward":null,"ambiguous":null,"reverse":null,"sea":null});
 fs::write(path,&result.bytes)?;
 fs::write(path.with_file_name("build_audit.json"),serde_json::to_vec_pretty(&result.audit)?)?;
 println!("{out} ({} bytes)",result.bytes.len())
 }
 [cmd,path] if cmd=="verify"||cmd=="attribution"=>{
 let data=fs::read(path)?;let d=Dict::open_verified(&data)?;
 let meta:Value=serde_json::from_str(d.metadata()?)?;
 if cmd=="verify"{println!("OK {:016x}",d.header().content_xxh3_64)}else{println!("{}",serde_json::to_string_pretty(&meta["source"])?)}
 }
 [cmd,path,input] if cmd=="forward"=>{
 let data=fs::read(path)?;let d=Dict::open(&data)?;
 println!("{:#?}",d.try_forward(input)?)
 }
 _=>return Err("usage: jgeocode build <source-dir> <file.jagc> | forward <file.jagc> <address> | verify|attribution <file.jagc>".into())
 }
    Ok(())
}
