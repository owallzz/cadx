//! AutoCAD custom/dynamic class registry (`CLASSES` section / `AcDb:Classes`).

use serde::{Deserialize, Serialize};

/// Definition of an AutoCAD class registered in the drawing's `CLASSES` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassDef {
    /// Class number (starts at `500` for custom/non-fixed classes).
    pub class_number: u16,
    /// Proxy capability bitflags (DXF group 90).
    pub proxy_flags: u16,
    /// Application name (DXF group 3, e.g. `"ObjectDBX Classes"`).
    pub app_name: String,
    /// C++ class name (DXF group 2, e.g. `"AcDbLwPolyline"`).
    pub cpp_class_name: String,
    /// DXF entity/object record name (DXF group 1, e.g. `"LWPOLYLINE"`).
    pub dxf_name: String,
    /// Was-a-zombie flag (DXF group 280).
    pub was_zombie: bool,
    /// `0x1F2` (498) for classes producing entities, `0x1F3` (499) for objects (DXF group 281).
    pub item_class_id: u16,
    /// Instance count in database (DXF group 91, R2004+).
    pub instance_count: u32,
    /// DWG version in which this class was introduced.
    pub dwg_version: u16,
    /// Maintenance release version.
    pub maintenance_version: u16,
}

impl ClassDef {
    pub const ENTITY_CLASS_ID: u16 = 0x1F2;
    pub const OBJECT_CLASS_ID: u16 = 0x1F3;

    pub fn is_entity_class(&self) -> bool {
        self.item_class_id == Self::ENTITY_CLASS_ID
    }
}

/// Registry of non-fixed AutoCAD classes (`class_number >= 500`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassRegistry {
    classes: Vec<ClassDef>,
}

impl ClassRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns all registered classes in registration order.
    pub fn iter(&self) -> impl Iterator<Item = &ClassDef> {
        self.classes.iter()
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    pub fn as_slice(&self) -> &[ClassDef] {
        &self.classes
    }

    pub fn clear(&mut self) {
        self.classes.clear();
    }

    /// Looks up a class definition by its DWG class number (`>= 500`).
    pub fn get_by_number(&self, class_number: u16) -> Option<&ClassDef> {
        self.classes.iter().find(|c| c.class_number == class_number)
    }

    /// Looks up a class definition by DXF class name (case-insensitive).
    pub fn get_by_dxf_name(&self, dxf_name: &str) -> Option<&ClassDef> {
        self.classes
            .iter()
            .find(|c| c.dxf_name.eq_ignore_ascii_case(dxf_name))
    }

    /// Inserts or updates a class definition, assigning a `class_number >= 500` if `0`.
    pub fn register(&mut self, mut def: ClassDef) -> u16 {
        if let Some(existing) = self
            .classes
            .iter_mut()
            .find(|c| c.dxf_name.eq_ignore_ascii_case(&def.dxf_name))
        {
            if def.class_number == 0 {
                def.class_number = existing.class_number;
            }
            existing.proxy_flags = def.proxy_flags;
            existing.app_name = def.app_name;
            existing.cpp_class_name = def.cpp_class_name;
            existing.was_zombie = def.was_zombie;
            existing.item_class_id = def.item_class_id;
            existing.instance_count = existing.instance_count.max(def.instance_count);
            return existing.class_number;
        }
        if def.class_number < 500 {
            let next_num = self
                .classes
                .iter()
                .map(|c| c.class_number)
                .max()
                .map_or(500, |m| m.saturating_add(1));
            def.class_number = next_num;
        }
        let num = def.class_number;
        self.classes.push(def);
        num
    }

    /// Ensures a standard built-in dynamic class (like `LWPOLYLINE`, `HATCH`, `LAYOUT`)
    /// is present in the registry and returns its class number.
    pub fn ensure_standard(&mut self, dxf_name: &str) -> Option<u16> {
        if let Some(existing) = self.get_by_dxf_name(dxf_name) {
            return Some(existing.class_number);
        }
        let template = standard_class_template(dxf_name)?;
        Some(self.register(template))
    }

    /// Ensures all standard AutoCAD classes commonly expected in modern drawings are registered.
    pub fn register_common_classes(&mut self) {
        for name in [
            "ACDBDICTIONARYWDFLT",
            "ACDBPLACEHOLDER",
            "LAYOUT",
            "LWPOLYLINE",
            "HATCH",
            "IMAGE",
            "IMAGEDEF",
            "IMAGEDEF_REACTOR",
            "RASTERVARIABLES",
            "WIPEOUT",
            "WIPEOUTVARIABLES",
            "SORTENTSTABLE",
            "XRECORD",
            "DICTIONARYVAR",
            "PLOTSETTINGS",
            "SPATIAL_FILTER",
            "SPATIAL_INDEX",
            "LAYER_INDEX",
            "IDBUFFER",
            "MATERIAL",
            "DBCOLOR",
            "VISUALSTYLE",
            "SCALE",
            "ACAD_TABLE",
            "TABLESTYLE",
            "TABLECONTENT",
            "TABLEGEOMETRY",
            "CELLSTYLEMAP",
            "MULTILEADER",
            "MLEADERSTYLE",
            "ARC_DIMENSION",
            "LARGE_RADIAL_DIMENSION",
            "FIELD",
            "FIELDLIST",
            "GEODATA",
        ] {
            let _ = self.ensure_standard(name);
        }
    }
}

fn standard_class_template(dxf_name: &str) -> Option<ClassDef> {
    let upper = dxf_name.to_ascii_uppercase();
    let (cpp, is_entity, flags, dwg_ver) = match upper.as_str() {
        "LWPOLYLINE" => ("AcDbPolyline", true, 0x0401, 21),
        "HATCH" => ("AcDbHatch", true, 0x0401, 21),
        "IMAGE" => ("AcDbRasterImage", true, 0x04FF, 21),
        "WIPEOUT" => ("AcDbWipeout", true, 0x04FF, 23),
        "ACAD_TABLE" => ("AcDbTable", true, 0x0401, 25),
        "MULTILEADER" | "MLEADER" => ("AcDbMLeader", true, 0x0401, 27),
        "ARC_DIMENSION" => ("AcDbArcDimension", true, 0x0401, 25),
        "LARGE_RADIAL_DIMENSION" => ("AcDbRadialDimensionLarge", true, 0x0401, 25),
        "OLE2FRAME" => ("AcDbOle2Frame", true, 0x0401, 21),
        "ACDBDICTIONARYWDFLT" => ("AcDbDictionaryWithDefault", false, 0x0000, 23),
        "ACDBPLACEHOLDER" => ("AcDbPlaceHolder", false, 0x0000, 23),
        "DICTIONARYVAR" => ("AcDbDictionaryVar", false, 0x0000, 21),
        "LAYOUT" => ("AcDbLayout", false, 0x0000, 23),
        "PLOTSETTINGS" => ("AcDbPlotSettings", false, 0x0000, 23),
        "IMAGEDEF" => ("AcDbRasterImageDef", false, 0x0000, 21),
        "IMAGEDEF_REACTOR" => ("AcDbRasterImageDefReactor", false, 0x0000, 21),
        "RASTERVARIABLES" => ("AcDbRasterVariables", false, 0x0000, 21),
        "WIPEOUTVARIABLES" => ("AcDbWipeoutVariables", false, 0x0000, 23),
        "SORTENTSTABLE" => ("AcDbSortentsTable", false, 0x0000, 21),
        "XRECORD" => ("AcDbXrecord", false, 0x0000, 21),
        "SPATIAL_FILTER" => ("AcDbSpatialFilter", false, 0x0000, 21),
        "SPATIAL_INDEX" => ("AcDbSpatialIndex", false, 0x0000, 21),
        "LAYER_INDEX" => ("AcDbLayerIndex", false, 0x0000, 21),
        "IDBUFFER" => ("AcDbIdBuffer", false, 0x0000, 21),
        "MATERIAL" => ("AcDbMaterial", false, 0x0400, 25),
        "DBCOLOR" => ("AcDbColor", false, 0x0400, 25),
        "VISUALSTYLE" => ("AcDbVisualStyle", false, 0x0401, 27),
        "SCALE" => ("AcDbScale", false, 0x0401, 27),
        "TABLESTYLE" => ("AcDbTableStyle", false, 0x0401, 25),
        "TABLECONTENT" => ("AcDbTableContent", false, 0x0401, 27),
        "TABLEGEOMETRY" => ("AcDbTableGeometry", false, 0x0401, 27),
        "CELLSTYLEMAP" => ("AcDbCellStyleMap", false, 0x0401, 27),
        "MLEADERSTYLE" => ("AcDbMLeaderStyle", false, 0x0401, 27),
        "FIELD" => ("AcDbField", false, 0x0480, 25),
        "FIELDLIST" => ("AcDbFieldList", false, 0x0480, 25),
        "GEODATA" => ("AcDbGeoData", false, 0x0FFF, 27),
        _ => return None,
    };

    Some(ClassDef {
        class_number: 0,
        proxy_flags: flags,
        app_name: "ObjectDBX Classes".to_string(),
        cpp_class_name: cpp.to_string(),
        dxf_name: upper,
        was_zombie: false,
        item_class_id: if is_entity {
            ClassDef::ENTITY_CLASS_ID
        } else {
            ClassDef::OBJECT_CLASS_ID
        },
        instance_count: 0,
        dwg_version: dwg_ver,
        maintenance_version: 0,
    })
}
