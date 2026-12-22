use lm_wasm_probe::lsb::{LiveParser, LsbScript, Reader};
use std::env;
use std::error::Error;
use std::fs;

fn main() -> Result<(), Box<dyn Error>> {
    let path = env::args().nth(1).ok_or("Usage: inspect_lsb <file.lsb>")?;

    let data = fs::read(&path)?;
    let script = LsbScript::parse(&data)?;

    let command_offset = data.len() - script.command_data.len();

    println!("========== RUST LSB INSPECT ==========");
    println!("File:                 {}", path);
    println!("File size:            {}", data.len());
    println!("Version:              {}", script.version);
    println!("Flags:                {}", script.flags);
    println!("Parameter rows:       {}", script.command_params.len());
    println!("Parameter row bytes:  {}", script.param_stream_size);
    println!("Commands count:       {}", script.commands_count);
    println!("Commands start:       {}", command_offset);
    println!("Command data bytes:   {}", script.command_data.len());

    println!("\n========== COMPONENT COUNTS ==========");

    for command_type in [
        0x08usize, 0x09, 0x0A, 0x0B, 0x0C, 0x17, 0x18, 0x19, 0x1E, 0x24, 0x25, 0x2A, 0x2B, 0x2C,
        0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x38, 0x3B, 0x3C,
    ] {
        println!(
            "type={:02X} components={}",
            command_type,
            script.component_count(command_type)?
        );
    }

    println!("\n========== FIRST COMMAND ==========");

    let mut r = Reader::new(&script.command_data);

    let command_type = r.read_u8()?;
    let indent = r.read_u32()?;
    let mute = r.read_u8()?;
    let not_update = r.read_u8()?;
    let line_no = r.read_u32()?;

    println!("Type:       0x{:02X}", command_type);
    println!("Indent:     {}", indent);
    println!("Mute:       {}", mute);
    println!("NotUpdate:  {}", not_update);
    println!("LineNo:     {}", line_no);

    if command_type == 0x04 {
        let page = r.read_pascal_bytes()?;
        let label = r.read_u32()?;
        let calc = LiveParser::parse(&mut r)?;

        println!("Command:    Jump");
        println!("Page:       {}", String::from_utf8_lossy(&page));
        println!("Label:      {}", label);
        println!("Calc entries: {}", calc.entries.len());

        if let Some(first) = calc.entries.first() {
            println!("\nFirst OpeData:");
            println!("  Type:     {}", first.type_id);
            println!("  Name:     {}", String::from_utf8_lossy(&first.name));
            println!("  Func:     {:?}", first.func);
            println!("  Operands: {}", first.operands.len());
        }
    } else {
        println!("First command is not Jump; only header was inspected.");
    }

    println!("\nBytes consumed in first command: {}", r.position());
    println!("Bytes remaining after first command: {}", r.remaining());

    println!("\n========== RESULT ==========");
    println!("Top-level LSB header parsed successfully.");
    println!("First command header parsed successfully.");

    Ok(())
}
