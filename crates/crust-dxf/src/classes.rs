//! DXF `CLASSES` section reader and writer (`R13+`).

use crate::tokenizer::{DxfEmitter, DxfToken};
use crust_core::classes::ClassDef;
use crust_core::error::Result;
use crust_core::version::CadVersion;
use crust_core::Document;

/// Reads tokens inside `SECTION / CLASSES` (between `2 CLASSES` and `0 ENDSEC`).
pub fn read_classes(tokens: &[DxfToken], doc: &mut Document) -> Result<()> {
    let mut i = 0usize;
    while i < tokens.len() {
        let tok = &tokens[i];
        if tok.code == 0 && tok.value.as_str() == Some("CLASS") {
            i += 1;
            let mut def = ClassDef {
                class_number: 0,
                proxy_flags: 0,
                app_name: String::new(),
                cpp_class_name: String::new(),
                dxf_name: String::new(),
                was_zombie: false,
                item_class_id: ClassDef::OBJECT_CLASS_ID,
                instance_count: 0,
                dwg_version: 21,
                maintenance_version: 0,
            };
            while i < tokens.len() && tokens[i].code != 0 {
                let t = &tokens[i];
                match t.code {
                    1 => def.dxf_name = t.value.clone().into_string(),
                    2 => def.cpp_class_name = t.value.clone().into_string(),
                    3 => def.app_name = t.value.clone().into_string(),
                    90 => {
                        if let Some(v) = t.value.as_i32() {
                            def.proxy_flags = v as u16;
                        }
                    }
                    91 => {
                        if let Some(v) = t.value.as_i32() {
                            def.instance_count = v.max(0) as u32;
                        }
                    }
                    280 => {
                        if let Some(v) = t.value.as_i32() {
                            def.was_zombie = v != 0;
                        }
                    }
                    281 => {
                        if let Some(v) = t.value.as_i32() {
                            def.item_class_id = if v != 0 {
                                ClassDef::ENTITY_CLASS_ID
                            } else {
                                ClassDef::OBJECT_CLASS_ID
                            };
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            if !def.dxf_name.is_empty() {
                doc.classes.register(def);
            }
        } else {
            i += 1;
        }
    }
    Ok(())
}

/// Emits the `CLASSES` section (`R13+`; skipped for `R12`).
pub fn write_classes(em: &mut DxfEmitter, doc: &Document) {
    let ver = doc.version();
    if !ver.requires_dxf_r13_structure() {
        return;
    }
    em.str(0, "SECTION");
    em.str(2, "CLASSES");

    for cls in doc.classes.iter() {
        em.str(0, "CLASS");
        em.str(1, &cls.dxf_name);
        em.str(2, &cls.cpp_class_name);
        em.str(3, &cls.app_name);
        em.i32(90, i32::from(cls.proxy_flags));
        if ver >= CadVersion::R2004 {
            em.i32(91, cls.instance_count as i32);
        }
        em.i16(280, i16::from(cls.was_zombie));
        em.i16(281, i16::from(cls.is_entity_class()));
    }

    em.str(0, "ENDSEC");
}
