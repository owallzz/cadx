//! Unified AutoCAD database (`Document` / `AcDbDatabase`) with ergonomic builders,
//! queries, spatial transforms, block explosion, `purge`, and `audit`.

use crate::classes::ClassRegistry;
use crate::entities::*;
use crate::error::{CadError, Diagnostic, Result};
use crate::handle::{Handle, HandleAllocator};
use crate::header::{Header, PreviewImage, SummaryInfo};
use crate::math::{BoundingBox3, Mat4, Ocs, Point2, Point3, Vec3};
use crate::objects::*;
use crate::style::{Color, LineWeight, Transparency};
use crate::tables::*;
use crate::version::CadVersion;
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Summary returned by [`Document::purge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PurgeReport {
    pub blocks_removed: usize,
    pub layers_removed: usize,
    pub linetypes_removed: usize,
    pub text_styles_removed: usize,
    pub dim_styles_removed: usize,
}

impl PurgeReport {
    pub fn total_removed(&self) -> usize {
        self.blocks_removed
            + self.layers_removed
            + self.linetypes_removed
            + self.text_styles_removed
            + self.dim_styles_removed
    }
}

/// Report returned by [`Document::audit`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuditReport {
    pub diagnostics: Vec<Diagnostic>,
    pub errors_found: usize,
    pub errors_fixed: usize,
}

/// Top-level CAD drawing database (`AcDbDatabase`), unified across DXF and DWG versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub header: Header,
    pub summary: SummaryInfo,
    pub preview: PreviewImage,
    pub classes: ClassRegistry,
    pub handles: HandleAllocator,
    pub root_dictionary_handle: Handle,

    // All 9 AutoCAD Symbol Tables
    pub blocks: SymbolTable<BlockRecord>,
    pub layers: SymbolTable<Layer>,
    pub text_styles: SymbolTable<TextStyle>,
    pub linetypes: SymbolTable<Linetype>,
    pub views: SymbolTable<View>,
    pub ucs_table: SymbolTable<Ucs>,
    pub vports: SymbolTable<Vport>,
    pub app_ids: SymbolTable<AppId>,
    pub dim_styles: SymbolTable<DimStyle>,

    // Arena storage for entities and non-graphical objects
    entities: IndexMap<Handle, Entity>,
    objects: IndexMap<Handle, CadObject>,

    /// R2013+ DataStorage section (`AcDb:AcDsPrototype_1b` / `ACDSDATA`).
    pub acds: AcDsDataStorage,
}

impl Default for Document {
    fn default() -> Self {
        Self::new(CadVersion::R2018)
    }
}

impl Document {
    /// Creates an empty, specification-compliant drawing database for `version`.
    pub fn new(version: CadVersion) -> Self {
        let mut handles = HandleAllocator::new(1);
        let mut header = Header::default_for_version(version);
        let mut classes = ClassRegistry::new();
        classes.register_common_classes();

        let blk_ctrl_h = handles.alloc();
        let lay_ctrl_h = handles.alloc();
        let sty_ctrl_h = handles.alloc();
        let ltp_ctrl_h = handles.alloc();
        let vw_ctrl_h = handles.alloc();
        let ucs_ctrl_h = handles.alloc();
        let vp_ctrl_h = handles.alloc();
        let app_ctrl_h = handles.alloc();
        let dim_ctrl_h = handles.alloc();
        let nod_h = handles.alloc();

        let mut blocks = SymbolTable::new(blk_ctrl_h);
        let mut layers = SymbolTable::new(lay_ctrl_h);
        let mut text_styles = SymbolTable::new(sty_ctrl_h);
        let mut linetypes = SymbolTable::new(ltp_ctrl_h);
        let views = SymbolTable::new(vw_ctrl_h);
        let ucs_table = SymbolTable::new(ucs_ctrl_h);
        let mut vports = SymbolTable::new(vp_ctrl_h);
        let mut app_ids = SymbolTable::new(app_ctrl_h);
        let mut dim_styles = SymbolTable::new(dim_ctrl_h);

        // Required AppId "ACAD"
        let acad_app_h = handles.alloc();
        app_ids.insert(AppId {
            handle: acad_app_h,
            owner_handle: app_ctrl_h,
            name: "ACAD".to_string(),
            ..Default::default()
        });

        // Required Linetypes: BYBLOCK, BYLAYER, CONTINUOUS
        let lt_byblock_h = handles.alloc();
        let lt_bylayer_h = handles.alloc();
        let lt_cont_h = handles.alloc();
        linetypes.insert(Linetype {
            handle: lt_byblock_h,
            owner_handle: ltp_ctrl_h,
            name: "BYBLOCK".to_string(),
            description: String::new(),
            ..Default::default()
        });
        linetypes.insert(Linetype {
            handle: lt_bylayer_h,
            owner_handle: ltp_ctrl_h,
            name: "BYLAYER".to_string(),
            description: String::new(),
            ..Default::default()
        });
        linetypes.insert(Linetype {
            handle: lt_cont_h,
            owner_handle: ltp_ctrl_h,
            name: "CONTINUOUS".to_string(),
            description: "Solid line".to_string(),
            ..Default::default()
        });
        header.celtype_handle = lt_bylayer_h;

        // Required Layer "0"
        let layer0_h = handles.alloc();
        layers.insert(Layer {
            handle: layer0_h,
            owner_handle: lay_ctrl_h,
            name: "0".to_string(),
            linetype_name: "CONTINUOUS".to_string(),
            linetype_handle: lt_cont_h,
            ..Default::default()
        });
        header.clayer_handle = layer0_h;

        // Required TextStyle "STANDARD"
        let sty_std_h = handles.alloc();
        text_styles.insert(TextStyle {
            handle: sty_std_h,
            owner_handle: sty_ctrl_h,
            name: "STANDARD".to_string(),
            ..Default::default()
        });
        header.textstyle_handle = sty_std_h;
        header.dim.dimtxsty_handle = sty_std_h;

        // Required DimStyle "STANDARD"
        let dim_std_h = handles.alloc();
        let mut default_dim = DimStyle {
            handle: dim_std_h,
            owner_handle: dim_ctrl_h,
            name: "STANDARD".to_string(),
            ..Default::default()
        };
        default_dim.vars.dimtxsty_handle = sty_std_h;
        dim_styles.insert(default_dim);
        header.dimstyle_handle = dim_std_h;

        // Default VPORT "*Active"
        let vp_active_h = handles.alloc();
        vports.insert(Vport {
            handle: vp_active_h,
            owner_handle: vp_ctrl_h,
            name: "*Active".to_string(),
            ..Default::default()
        });

        // Required Block Records: *Model_Space and *Paper_Space
        let ms_h = handles.alloc();
        let ms_begin_h = handles.alloc();
        let ms_end_h = handles.alloc();
        let ps_h = handles.alloc();
        let ps_begin_h = handles.alloc();
        let ps_end_h = handles.alloc();

        // Standard Named Object Dictionary hierarchy
        let mut objects = IndexMap::new();
        let dict_group_h = handles.alloc();
        let dict_plotstyle_h = handles.alloc();
        let plotstyle_normal_h = handles.alloc();
        let dict_mlinestyle_h = handles.alloc();
        let mlinestyle_std_h = handles.alloc();
        let dict_layout_h = handles.alloc();
        let layout_model_h = handles.alloc();
        let layout_paper_h = handles.alloc();
        let dict_color_h = handles.alloc();
        let dict_material_h = handles.alloc();
        let dict_plotsettings_h = handles.alloc();
        let dict_scalelist_h = handles.alloc();
        let scale_1_1_h = handles.alloc();
        let dict_tablestyle_h = handles.alloc();
        let tablestyle_std_h = handles.alloc();
        let dict_mleaderstyle_h = handles.alloc();
        let mleaderstyle_std_h = handles.alloc();
        let dict_visualstyle_h = handles.alloc();

        blocks.insert(BlockRecord {
            handle: ms_h,
            owner_handle: blk_ctrl_h,
            name: "*Model_Space".to_string(),
            block_begin_handle: ms_begin_h,
            endblk_handle: ms_end_h,
            layout_handle: layout_model_h,
            ..Default::default()
        });
        blocks.insert(BlockRecord {
            handle: ps_h,
            owner_handle: blk_ctrl_h,
            name: "*Paper_Space".to_string(),
            block_begin_handle: ps_begin_h,
            endblk_handle: ps_end_h,
            layout_handle: layout_paper_h,
            ..Default::default()
        });

        let mut nod_entries = IndexMap::new();
        nod_entries.insert("ACAD_COLOR".to_string(), dict_color_h);
        nod_entries.insert("ACAD_GROUP".to_string(), dict_group_h);
        nod_entries.insert("ACAD_LAYOUT".to_string(), dict_layout_h);
        nod_entries.insert("ACAD_MATERIAL".to_string(), dict_material_h);
        nod_entries.insert("ACAD_MLEADERSTYLE".to_string(), dict_mleaderstyle_h);
        nod_entries.insert("ACAD_MLINESTYLE".to_string(), dict_mlinestyle_h);
        nod_entries.insert("ACAD_PLOTSETTINGS".to_string(), dict_plotsettings_h);
        nod_entries.insert("ACAD_PLOTSTYLENAME".to_string(), dict_plotstyle_h);
        nod_entries.insert("ACAD_SCALELIST".to_string(), dict_scalelist_h);
        nod_entries.insert("ACAD_TABLESTYLE".to_string(), dict_tablestyle_h);
        nod_entries.insert("ACAD_VISUALSTYLE".to_string(), dict_visualstyle_h);

        objects.insert(
            nod_h,
            CadObject::new(
                nod_h,
                Handle::NULL,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: nod_entries,
                }),
            ),
        );

        let empty_dicts = [
            dict_color_h,
            dict_group_h,
            dict_material_h,
            dict_plotsettings_h,
            dict_visualstyle_h,
        ];
        for dh in empty_dicts {
            objects.insert(
                dh,
                CadObject::new(
                    dh,
                    nod_h,
                    CadObjectKind::Dictionary(DictionaryObject::default()),
                ),
            );
        }

        // ACAD_PLOTSTYLENAME -> Normal Placeholder
        let mut ps_entries = IndexMap::new();
        ps_entries.insert("Normal".to_string(), plotstyle_normal_h);
        objects.insert(
            dict_plotstyle_h,
            CadObject::new(
                dict_plotstyle_h,
                nod_h,
                CadObjectKind::DictionaryWithDefault(DictionaryWithDefaultObject {
                    dictionary: DictionaryObject {
                        hard_owner: false,
                        duplicate_cloning: 1,
                        entries: ps_entries,
                    },
                    default_handle: plotstyle_normal_h,
                }),
            ),
        );
        objects.insert(
            plotstyle_normal_h,
            CadObject::new(plotstyle_normal_h, dict_plotstyle_h, CadObjectKind::Placeholder),
        );
        header.cepsnid_handle = plotstyle_normal_h;

        // ACAD_MLINESTYLE -> STANDARD
        let mut ml_entries = IndexMap::new();
        ml_entries.insert("STANDARD".to_string(), mlinestyle_std_h);
        objects.insert(
            dict_mlinestyle_h,
            CadObject::new(
                dict_mlinestyle_h,
                nod_h,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: ml_entries,
                }),
            ),
        );
        objects.insert(
            mlinestyle_std_h,
            CadObject::new(
                mlinestyle_std_h,
                dict_mlinestyle_h,
                CadObjectKind::MLineStyle(MLineStyleObject::default()),
            ),
        );
        header.cmlstyle_handle = mlinestyle_std_h;

        // ACAD_LAYOUT -> Model + Layout1
        let mut layout_entries = IndexMap::new();
        layout_entries.insert("Model".to_string(), layout_model_h);
        layout_entries.insert("Layout1".to_string(), layout_paper_h);
        objects.insert(
            dict_layout_h,
            CadObject::new(
                dict_layout_h,
                nod_h,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: layout_entries,
                }),
            ),
        );
        objects.insert(
            layout_model_h,
            CadObject::new(
                layout_model_h,
                dict_layout_h,
                CadObjectKind::Layout(LayoutObject {
                    name: "Model".to_string(),
                    tab_order: 0,
                    block_record_handle: ms_h,
                    control_flags: 1,
                    ..Default::default()
                }),
            ),
        );
        objects.insert(
            layout_paper_h,
            CadObject::new(
                layout_paper_h,
                dict_layout_h,
                CadObjectKind::Layout(LayoutObject {
                    name: "Layout1".to_string(),
                    tab_order: 1,
                    block_record_handle: ps_h,
                    control_flags: 1,
                    ..Default::default()
                }),
            ),
        );

        // ACAD_SCALELIST -> A0 (1:1)
        let mut scale_entries = IndexMap::new();
        scale_entries.insert("A0".to_string(), scale_1_1_h);
        objects.insert(
            dict_scalelist_h,
            CadObject::new(
                dict_scalelist_h,
                nod_h,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: scale_entries,
                }),
            ),
        );
        objects.insert(
            scale_1_1_h,
            CadObject::new(
                scale_1_1_h,
                dict_scalelist_h,
                CadObjectKind::Scale(ScaleObject::default()),
            ),
        );

        // ACAD_TABLESTYLE -> Standard
        let mut ts_entries = IndexMap::new();
        ts_entries.insert("Standard".to_string(), tablestyle_std_h);
        objects.insert(
            dict_tablestyle_h,
            CadObject::new(
                dict_tablestyle_h,
                nod_h,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: ts_entries,
                }),
            ),
        );
        objects.insert(
            tablestyle_std_h,
            CadObject::new(
                tablestyle_std_h,
                dict_tablestyle_h,
                CadObjectKind::TableStyle(TableStyleObject {
                    name: "Standard".to_string(),
                    ..Default::default()
                }),
            ),
        );

        // ACAD_MLEADERSTYLE -> Standard
        let mut mls_entries = IndexMap::new();
        mls_entries.insert("Standard".to_string(), mleaderstyle_std_h);
        objects.insert(
            dict_mleaderstyle_h,
            CadObject::new(
                dict_mleaderstyle_h,
                nod_h,
                CadObjectKind::Dictionary(DictionaryObject {
                    hard_owner: false,
                    duplicate_cloning: 1,
                    entries: mls_entries,
                }),
            ),
        );
        objects.insert(
            mleaderstyle_std_h,
            CadObject::new(
                mleaderstyle_std_h,
                dict_mleaderstyle_h,
                CadObjectKind::MLeaderStyle(MLeaderStyleObject {
                    text_style_handle: sty_std_h,
                    ..Default::default()
                }),
            ),
        );

        header.handseed = handles.seed();

        Self {
            header,
            summary: SummaryInfo::default(),
            preview: PreviewImage::default(),
            classes,
            handles,
            root_dictionary_handle: nod_h,
            blocks,
            layers,
            text_styles,
            linetypes,
            views,
            ucs_table,
            vports,
            app_ids,
            dim_styles,
            entities: IndexMap::new(),
            objects,
            acds: AcDsDataStorage::default(),
        }
    }

    /// Creates a minimal raw document without pre-populating default objects,
    /// intended for binary/text readers reconstructing handle tables from disk.
    pub fn empty_raw(version: CadVersion) -> Self {
        Self {
            header: Header::default_for_version(version),
            summary: SummaryInfo::default(),
            preview: PreviewImage::default(),
            classes: ClassRegistry::new(),
            handles: HandleAllocator::new(1),
            root_dictionary_handle: Handle::NULL,
            blocks: SymbolTable::default(),
            layers: SymbolTable::default(),
            text_styles: SymbolTable::default(),
            linetypes: SymbolTable::default(),
            views: SymbolTable::default(),
            ucs_table: SymbolTable::default(),
            vports: SymbolTable::default(),
            app_ids: SymbolTable::default(),
            dim_styles: SymbolTable::default(),
            entities: IndexMap::new(),
            objects: IndexMap::new(),
            acds: AcDsDataStorage::default(),
        }
    }

    /// Returns the active CAD version.
    pub fn version(&self) -> CadVersion {
        self.header.version
    }

    /// Updates the drawing version and adjusts text encoding if needed.
    pub fn set_version(&mut self, version: CadVersion) {
        self.header.version = version;
        self.header.maintenance_version = version.default_maintenance_version();
        if version.uses_utf8_dxf() {
            self.header.codepage = crate::codepage::CodePage::Utf8;
        }
    }

    /// Synchronizes `header.handseed` with the internal [`HandleAllocator`].
    pub fn sync_handseed(&mut self) {
        self.header.handseed = self.handles.seed();
    }

    /// Returns an immutable view over `*Model_Space`.
    pub fn model_space(&self) -> SpaceRef<'_> {
        let block = self
            .blocks
            .get_by_name("*Model_Space")
            .or_else(|| self.blocks.iter().next());
        SpaceRef {
            doc: self,
            block_handle: block.map(|b| b.handle).unwrap_or(Handle::NULL),
        }
    }

    /// Returns a mutable view over `*Model_Space`.
    pub fn model_space_mut(&mut self) -> SpaceMut<'_> {
        let bh = self
            .blocks
            .get_by_name("*Model_Space")
            .map(|b| b.handle)
            .unwrap_or_else(|| self.ensure_block("*Model_Space", Point3::ZERO));
        SpaceMut {
            doc: self,
            block_handle: bh,
        }
    }

    /// Returns an immutable view over `*Paper_Space`.
    pub fn paper_space(&self) -> SpaceRef<'_> {
        let block = self
            .blocks
            .get_by_name("*Paper_Space")
            .or_else(|| self.blocks.iter().find(|b| b.is_paper_space()));
        SpaceRef {
            doc: self,
            block_handle: block.map(|b| b.handle).unwrap_or(Handle::NULL),
        }
    }

    /// Returns a mutable view over `*Paper_Space`.
    pub fn paper_space_mut(&mut self) -> SpaceMut<'_> {
        let bh = self
            .blocks
            .get_by_name("*Paper_Space")
            .map(|b| b.handle)
            .unwrap_or_else(|| self.ensure_block("*Paper_Space", Point3::ZERO));
        SpaceMut {
            doc: self,
            block_handle: bh,
        }
    }

    /// Returns an immutable view over the named block, if present.
    pub fn block(&self, name: &str) -> Option<SpaceRef<'_>> {
        self.blocks.get_by_name(name).map(|b| SpaceRef {
            doc: self,
            block_handle: b.handle,
        })
    }

    /// Returns a mutable view over the named block, if present.
    pub fn block_mut(&mut self, name: &str) -> Option<SpaceMut<'_>> {
        self.blocks.get_by_name(name).map(|b| b.handle).map(move |bh| SpaceMut {
            doc: self,
            block_handle: bh,
        })
    }

    /// Ensures a block record with `name` exists and returns its handle.
    pub fn ensure_block(&mut self, name: &str, origin: Point3) -> Handle {
        if let Some(existing) = self.blocks.get_by_name(name) {
            return existing.handle;
        }
        let h = self.handles.alloc();
        let begin_h = self.handles.alloc();
        let end_h = self.handles.alloc();
        let owner = self.blocks.handle;
        self.blocks.insert(BlockRecord {
            handle: h,
            owner_handle: owner,
            name: name.to_string(),
            origin,
            block_begin_handle: begin_h,
            endblk_handle: end_h,
            is_anonymous: name.starts_with('*'),
            ..Default::default()
        });
        self.sync_handseed();
        h
    }

    /// Creates (or returns existing) named block and gives a mutable view to populate its entities.
    pub fn create_block(&mut self, name: &str, origin: Point3) -> SpaceMut<'_> {
        let bh = self.ensure_block(name, origin);
        SpaceMut {
            doc: self,
            block_handle: bh,
        }
    }

    /// Ensures a layer with `name` exists (creating it with `color` if absent) and returns its handle.
    pub fn ensure_layer(&mut self, name: &str, color: Color) -> Handle {
        if let Some(existing) = self.layers.get_by_name(name) {
            return existing.handle;
        }
        let h = self.handles.alloc();
        let lt_h = self
            .linetypes
            .get_by_name("CONTINUOUS")
            .map(|l| l.handle)
            .unwrap_or(Handle::NULL);
        self.layers.insert(Layer {
            handle: h,
            owner_handle: self.layers.handle,
            name: name.to_string(),
            color,
            linetype_handle: lt_h,
            ..Default::default()
        });
        self.sync_handseed();
        h
    }

    /// Inserts or replaces a layer record (allocating a handle if `NULL`).
    pub fn add_layer(&mut self, mut layer: Layer) -> Handle {
        if layer.handle.is_null() {
            layer.handle = self.handles.alloc();
        } else {
            self.handles.observe(layer.handle);
        }
        if layer.linetype_handle.is_null() {
            if let Some(lt) = self.linetypes.get_by_name(&layer.linetype_name) {
                layer.linetype_handle = lt.handle;
            }
        }
        let h = self.layers.insert(layer);
        self.sync_handseed();
        h
    }

    /// Inserts or replaces a linetype record (allocating a handle if `NULL`).
    pub fn add_linetype(&mut self, mut lt: Linetype) -> Handle {
        if lt.handle.is_null() {
            lt.handle = self.handles.alloc();
        } else {
            self.handles.observe(lt.handle);
        }
        let h = self.linetypes.insert(lt);
        self.sync_handseed();
        h
    }

    /// Inserts or replaces a text style record (allocating a handle if `NULL`).
    pub fn add_text_style(&mut self, mut style: TextStyle) -> Handle {
        if style.handle.is_null() {
            style.handle = self.handles.alloc();
        } else {
            self.handles.observe(style.handle);
        }
        let h = self.text_styles.insert(style);
        self.sync_handseed();
        h
    }

    /// Ensures a registered `APPID` exists for XDATA / EED and returns its handle.
    pub fn ensure_app_id(&mut self, name: &str) -> Handle {
        if let Some(existing) = self.app_ids.get_by_name(name) {
            return existing.handle;
        }
        let h = self.handles.alloc();
        self.app_ids.insert(AppId {
            handle: h,
            owner_handle: self.app_ids.handle,
            name: name.to_string(),
            ..Default::default()
        });
        self.sync_handseed();
        h
    }

    /// Looks up any entity in the database by handle.
    pub fn entity(&self, handle: Handle) -> Option<&Entity> {
        self.entities.get(&handle)
    }

    /// Looks up a mutable entity in the database by handle.
    pub fn entity_mut(&mut self, handle: Handle) -> Option<&mut Entity> {
        self.entities.get_mut(&handle)
    }

    /// Inserts an entity into the database arena and attaches its handle to `owner_block_handle`
    /// if provided and not already present.
    pub fn insert_entity_raw(&mut self, mut entity: Entity, owner_block_handle: Handle) -> Handle {
        if entity.common.handle.is_null() {
            entity.common.handle = self.handles.alloc();
        } else {
            self.handles.observe(entity.common.handle);
        }
        if entity.common.owner_handle.is_null() && !owner_block_handle.is_null() {
            entity.common.owner_handle = owner_block_handle;
        }
        let handle = entity.common.handle;
        self.entities.insert(handle, entity);
        if !owner_block_handle.is_null() {
            if let Some(blk) = self.blocks.get_mut(owner_block_handle) {
                if !blk.entity_handles.contains(&handle) {
                    blk.entity_handles.push(handle);
                }
            }
        }
        self.sync_handseed();
        handle
    }

    /// Removes an entity by handle and unlinks it from its owning block record.
    pub fn remove_entity(&mut self, handle: Handle) -> Option<Entity> {
        let removed = self.entities.shift_remove(&handle)?;
        if let Some(blk) = self.blocks.get_mut(removed.common.owner_handle) {
            blk.entity_handles.retain(|&h| h != handle);
        } else {
            for blk in self.blocks.iter_mut() {
                blk.entity_handles.retain(|&h| h != handle);
            }
        }
        Some(removed)
    }

    /// Iterates over all entities in the database in arena insertion order.
    pub fn all_entities(&self) -> impl Iterator<Item = &Entity> {
        self.entities.values()
    }

    /// Returns total number of entities across all blocks and spaces.
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Iterates over entities belonging to a named layer (case-insensitive).
    pub fn entities_on_layer<'a>(&'a self, layer: &'a str) -> impl Iterator<Item = &'a Entity> {
        self.entities
            .values()
            .filter(move |e| e.common.layer.eq_ignore_ascii_case(layer))
    }

    /// Looks up a non-graphical database object by handle.
    pub fn object(&self, handle: Handle) -> Option<&CadObject> {
        self.objects.get(&handle)
    }

    /// Looks up a mutable non-graphical database object by handle.
    pub fn object_mut(&mut self, handle: Handle) -> Option<&mut CadObject> {
        self.objects.get_mut(&handle)
    }

    /// Inserts a non-graphical database object, allocating a handle if `NULL`.
    pub fn insert_object(&mut self, mut obj: CadObject) -> Handle {
        if obj.common.handle.is_null() {
            obj.common.handle = self.handles.alloc();
        } else {
            self.handles.observe(obj.common.handle);
        }
        let h = obj.common.handle;
        self.objects.insert(h, obj);
        self.sync_handseed();
        h
    }

    /// Removes a non-graphical object by handle.
    pub fn remove_object(&mut self, handle: Handle) -> Option<CadObject> {
        self.objects.shift_remove(&handle)
    }

    /// Iterates over all non-graphical objects in insertion order.
    pub fn all_objects(&self) -> impl Iterator<Item = &CadObject> {
        self.objects.values()
    }

    /// Returns total number of non-graphical objects.
    pub fn object_count(&self) -> usize {
        self.objects.len()
    }

    /// Resolves effective `[r, g, b]` color for an entity (walking `ByLayer`, optionally `ByBlock`).
    pub fn resolve_entity_color(&self, entity: &Entity, block_color: Option<&Color>) -> [u8; 3] {
        let layer_color = self
            .layers
            .get(entity.common.layer_handle)
            .or_else(|| self.layers.get_by_name(&entity.common.layer))
            .map(|l| &l.color);
        entity.common.color.resolve_rgb(layer_color, block_color)
    }

    /// Resolves effective lineweight in mm for an entity.
    pub fn resolve_entity_lineweight_mm(&self, entity: &Entity) -> f64 {
        match entity.common.lineweight {
            LineWeight::ByLayer => self
                .layers
                .get(entity.common.layer_handle)
                .or_else(|| self.layers.get_by_name(&entity.common.layer))
                .and_then(|l| l.lineweight.to_mm())
                .unwrap_or(0.25),
            LineWeight::ByBlock | LineWeight::Default => 0.25,
            LineWeight::Millimeters(v) => (v as f64 / 100.0).max(0.05),
        }
    }

    /// Computes the world-space axis-aligned bounding box of `*Model_Space`.
    pub fn bounding_box(&self) -> Option<BoundingBox3> {
        let mut bbox: Option<BoundingBox3> = None;
        for entity in self.model_space().entities() {
            if let Some(eb) = self.entity_bounding_box_recursive(entity, Mat4::IDENTITY, 0) {
                bbox = BoundingBox3::union(bbox, Some(eb));
            }
        }
        bbox
    }

    /// Updates `header.extmin` / `header.extmax` from current `*Model_Space` entities.
    pub fn recompute_extents(&mut self) {
        if let Some(b) = self.bounding_box() {
            self.header.extmin = b.min;
            self.header.extmax = b.max;
        }
    }

    fn entity_bounding_box_recursive(
        &self,
        entity: &Entity,
        xform: Mat4,
        depth: usize,
    ) -> Option<BoundingBox3> {
        if depth > 32 {
            return None;
        }
        let mut acc: Option<BoundingBox3> = None;
        let mut push_pt = |p: Point3| {
            let wp = xform.transform_point(p);
            match &mut acc {
                Some(b) => b.expand(wp),
                None => acc = Some(BoundingBox3::from_point(wp)),
            }
        };

        match &entity.kind {
            EntityKind::Point(p) => push_pt(p.position),
            EntityKind::Line(l) => {
                push_pt(l.start);
                push_pt(l.end);
            }
            EntityKind::Circle(c) => {
                let ocs = Ocs::from_normal(c.extrusion);
                for (dx, dy) in [(-c.radius, 0.0), (c.radius, 0.0), (0.0, -c.radius), (0.0, c.radius)] {
                    push_pt(ocs.ocs_to_wcs(Point3::new(c.center.x + dx, c.center.y + dy, c.center.z)));
                }
            }
            EntityKind::Arc(a) => {
                let ocs = Ocs::from_normal(a.extrusion);
                for pt in crate::tessellate::tessellate_arc_points(a, 32) {
                    push_pt(ocs.ocs_to_wcs(pt));
                }
            }
            EntityKind::Ellipse(e) => {
                for pt in crate::tessellate::tessellate_ellipse_points(e, 32) {
                    push_pt(pt);
                }
            }
            EntityKind::Ray(r) => {
                push_pt(r.base_point);
            }
            EntityKind::XLine(x) => {
                push_pt(x.base_point);
            }
            EntityKind::Solid(s) => {
                let ocs = Ocs::from_normal(s.extrusion);
                for c in s.corners {
                    push_pt(ocs.ocs_to_wcs(Point3::new(c.x, c.y, s.elevation)));
                }
            }
            EntityKind::Trace(t) => {
                let ocs = Ocs::from_normal(t.extrusion);
                for c in t.corners {
                    push_pt(ocs.ocs_to_wcs(Point3::new(c.x, c.y, t.elevation)));
                }
            }
            EntityKind::Face3D(f) => {
                for c in f.corners {
                    push_pt(c);
                }
            }
            EntityKind::LwPolyline(lp) => {
                let ocs = Ocs::from_normal(lp.extrusion);
                for pt in crate::tessellate::tessellate_lwpolyline(lp, 16) {
                    push_pt(ocs.ocs_to_wcs(Point3::new(pt.x, pt.y, lp.elevation)));
                }
            }
            EntityKind::Polyline2D(p2) => {
                let ocs = Ocs::from_normal(p2.extrusion);
                for pt in crate::tessellate::tessellate_polyline2d(p2, 16) {
                    push_pt(ocs.ocs_to_wcs(Point3::new(pt.x, pt.y, p2.elevation)));
                }
            }
            EntityKind::Polyline3D(p3) => {
                for &pt in &p3.vertices {
                    push_pt(pt);
                }
            }
            EntityKind::PolygonMesh(pm) => {
                for &pt in &pm.vertices {
                    push_pt(pt);
                }
            }
            EntityKind::PolyfaceMesh(pf) => {
                for &pt in &pf.vertices {
                    push_pt(pt);
                }
            }
            EntityKind::Spline(s) => {
                for pt in crate::tessellate::tessellate_spline(s, 16) {
                    push_pt(pt);
                }
            }
            EntityKind::Text(t) => {
                let ocs = Ocs::from_normal(t.extrusion);
                push_pt(ocs.ocs_to_wcs(t.insertion_point));
                if let Some(ap) = t.alignment_point {
                    push_pt(ocs.ocs_to_wcs(ap));
                }
            }
            EntityKind::MText(m) => {
                push_pt(m.insertion_point);
            }
            EntityKind::Attrib(a) => {
                let ocs = Ocs::from_normal(a.attr.extrusion);
                push_pt(ocs.ocs_to_wcs(a.attr.insertion_point));
            }
            EntityKind::Attdef(a) => {
                let ocs = Ocs::from_normal(a.attr.extrusion);
                push_pt(ocs.ocs_to_wcs(a.attr.insertion_point));
            }
            EntityKind::Insert(ins) => {
                let block = self
                    .blocks
                    .get(ins.block_handle)
                    .or_else(|| self.blocks.get_by_name(&ins.block_name));
                if let Some(blk) = block {
                    for mat in insert_grid_matrices(ins, blk.origin) {
                        let combined = xform * mat;
                        for &eh in &blk.entity_handles {
                            if let Some(child) = self.entities.get(&eh) {
                                if let Some(cb) =
                                    self.entity_bounding_box_recursive(child, combined, depth + 1)
                                {
                                    acc = BoundingBox3::union(acc, Some(cb));
                                }
                            }
                        }
                    }
                } else {
                    push_pt(ins.position);
                }
            }
            EntityKind::Hatch(h) => {
                let ocs = Ocs::from_normal(h.extrusion);
                for loop_path in &h.loops {
                    for pt in crate::tessellate::tessellate_hatch_loop(loop_path, 16) {
                        push_pt(ocs.ocs_to_wcs(Point3::new(pt.x, pt.y, h.elevation)));
                    }
                }
            }
            EntityKind::Dimension(d) => {
                push_pt(d.common.definition_point);
                push_pt(d.common.text_midpoint);
            }
            EntityKind::Leader(l) => {
                for &pt in &l.vertices {
                    push_pt(pt);
                }
            }
            EntityKind::MLeader(ml) => {
                push_pt(ml.base_point);
                for br in &ml.branches {
                    for line in &br.lines {
                        for &pt in &line.vertices {
                            push_pt(pt);
                        }
                    }
                }
            }
            EntityKind::Tolerance(t) => push_pt(t.insertion_point),
            EntityKind::MLine(m) => {
                for v in &m.vertices {
                    push_pt(v.position);
                }
            }
            EntityKind::Viewport(vp) => {
                push_pt(Point3::new(
                    vp.center.x - vp.width * 0.5,
                    vp.center.y - vp.height * 0.5,
                    vp.center.z,
                ));
                push_pt(Point3::new(
                    vp.center.x + vp.width * 0.5,
                    vp.center.y + vp.height * 0.5,
                    vp.center.z,
                ));
            }
            EntityKind::Image(img) | EntityKind::Wipeout(img) => {
                push_pt(img.insertion_point);
                push_pt(img.insertion_point + img.u_vector * img.image_size.x + img.v_vector * img.image_size.y);
            }
            EntityKind::Table(t) => push_pt(t.insertion_point),
            EntityKind::Shape(s) => {
                let ocs = Ocs::from_normal(s.extrusion);
                push_pt(ocs.ocs_to_wcs(s.position));
            }
            EntityKind::Mesh(m) => {
                for &v in &m.vertices {
                    push_pt(v);
                }
            }
            EntityKind::Ole2Frame(o) => {
                push_pt(o.upper_left);
                push_pt(o.lower_right);
            }
            EntityKind::Underlay(u) => push_pt(u.insertion_point),
            EntityKind::Solid3D(_)
            | EntityKind::Body(_)
            | EntityKind::Region(_)
            | EntityKind::ProxyEntity(_) => {}
        }
        acc
    }

    /// Applies a 3D homogeneous transformation `mat` to a single entity in place.
    pub fn transform_entity(&mut self, handle: Handle, mat: Mat4) -> Result<()> {
        let entity = self
            .entities
            .get_mut(&handle)
            .ok_or_else(|| CadError::MissingHandle(handle.to_hex()))?;
        apply_matrix_to_entity(entity, mat);
        Ok(())
    }

    /// Applies `mat` to all entities in `*Model_Space`.
    pub fn transform_model_space(&mut self, mat: Mat4) {
        let handles: Vec<Handle> = self
            .blocks
            .get_by_name("*Model_Space")
            .map(|b| b.entity_handles.clone())
            .unwrap_or_default();
        for h in handles {
            if let Some(e) = self.entities.get_mut(&h) {
                apply_matrix_to_entity(e, mat);
            }
        }
    }

    /// Explodes an `INSERT` (including `MINSERT` grid instances) or polyline into constituent
    /// entities added to the parent block space, removing the original entity on success.
    pub fn explode_entity(&mut self, handle: Handle) -> Result<Vec<Handle>> {
        let orig = self
            .entities
            .get(&handle)
            .cloned()
            .ok_or_else(|| CadError::MissingHandle(handle.to_hex()))?;
        let owner_block = orig.common.owner_handle;
        let mut created = Vec::new();

        match orig.kind {
            EntityKind::Insert(ref ins) => {
                let block = self
                    .blocks
                    .get(ins.block_handle)
                    .or_else(|| self.blocks.get_by_name(&ins.block_name))
                    .cloned()
                    .ok_or_else(|| {
                        CadError::MissingHandle(format!("block '{}'", ins.block_name))
                    })?;
                let matrices = insert_grid_matrices(ins, block.origin);
                for xform in matrices {
                    for &child_h in &block.entity_handles {
                        if let Some(mut child) = self.entities.get(&child_h).cloned() {
                            child.common.handle = Handle::NULL;
                            child.common.owner_handle = owner_block;
                            if matches!(child.common.color, Color::ByBlock) {
                                child.common.color = orig.common.color.clone();
                            }
                            if matches!(child.common.lineweight, LineWeight::ByBlock) {
                                child.common.lineweight = orig.common.lineweight;
                            }
                            if matches!(child.common.transparency, Transparency::ByBlock) {
                                child.common.transparency = orig.common.transparency;
                            }
                            apply_matrix_to_entity(&mut child, xform);
                            let nh = self.insert_entity_raw(child, owner_block);
                            created.push(nh);
                        }
                    }
                }
                self.remove_entity(handle);
                Ok(created)
            }
            EntityKind::LwPolyline(ref lp) => {
                let ocs = Ocs::from_normal(lp.extrusion);
                let n = lp.vertices.len();
                if n >= 2 {
                    let count = if lp.is_closed() { n } else { n - 1 };
                    for i in 0..count {
                        let a = &lp.vertices[i];
                        let b = &lp.vertices[(i + 1) % n];
                        let child_kind = if a.bulge.abs() < 1e-12 {
                            EntityKind::Line(LineEntity {
                                start: ocs.ocs_to_wcs(Point3::new(a.x, a.y, lp.elevation)),
                                end: ocs.ocs_to_wcs(Point3::new(b.x, b.y, lp.elevation)),
                                thickness: lp.thickness,
                                extrusion: lp.extrusion,
                            })
                        } else {
                            let (center, radius, start_ang, end_ang) =
                                bulge_to_arc_params(Point2::new(a.x, a.y), Point2::new(b.x, b.y), a.bulge);
                            EntityKind::Arc(ArcEntity {
                                center: Point3::new(center.x, center.y, lp.elevation),
                                radius,
                                start_angle: start_ang,
                                end_angle: end_ang,
                                thickness: lp.thickness,
                                extrusion: lp.extrusion,
                            })
                        };
                        let mut child = Entity::new(child_kind);
                        child.common = orig.common.clone();
                        child.common.handle = Handle::NULL;
                        let nh = self.insert_entity_raw(child, owner_block);
                        created.push(nh);
                    }
                }
                self.remove_entity(handle);
                Ok(created)
            }
            _ => Err(CadError::InvalidGeometry(format!(
                "entity type '{}' cannot be exploded",
                orig.type_name()
            ))),
        }
    }

    /// Removes unreferenced named blocks, layers, linetypes, text styles, and dim styles.
    pub fn purge(&mut self) -> PurgeReport {
        let mut report = PurgeReport::default();

        // Iteratively remove unreferenced non-system blocks (handles nested INSERTs)
        loop {
            let mut used_blocks: HashSet<String> = HashSet::new();
            for e in self.entities.values() {
                if let EntityKind::Insert(ins) = &e.kind {
                    used_blocks.insert(ins.block_name.to_ascii_uppercase());
                }
            }
            let to_remove: Vec<Handle> = self
                .blocks
                .iter()
                .filter(|b| {
                    !b.is_model_space()
                        && !b.is_paper_space()
                        && !b.name.starts_with('*')
                        && !used_blocks.contains(&b.name.to_ascii_uppercase())
                })
                .map(|b| b.handle)
                .collect();
            if to_remove.is_empty() {
                break;
            }
            for bh in to_remove {
                if let Some(blk) = self.blocks.remove(bh) {
                    for eh in blk.entity_handles {
                        self.entities.shift_remove(&eh);
                    }
                    report.blocks_removed += 1;
                }
            }
        }

        let mut used_layers: HashSet<String> = HashSet::new();
        used_layers.insert("0".to_string());
        used_layers.insert("DEFPOINTS".to_string());
        used_layers.insert(self.header.clayer_name.to_ascii_uppercase());

        let mut used_linetypes: HashSet<String> = HashSet::new();
        used_linetypes.insert("CONTINUOUS".to_string());
        used_linetypes.insert("BYLAYER".to_string());
        used_linetypes.insert("BYBLOCK".to_string());

        let mut used_styles: HashSet<String> = HashSet::new();
        used_styles.insert("STANDARD".to_string());
        used_styles.insert(self.header.textstyle_name.to_ascii_uppercase());

        let mut used_dimstyles: HashSet<String> = HashSet::new();
        used_dimstyles.insert("STANDARD".to_string());
        used_dimstyles.insert(self.header.dimstyle_name.to_ascii_uppercase());

        for e in self.entities.values() {
            used_layers.insert(e.common.layer.to_ascii_uppercase());
            used_linetypes.insert(e.common.linetype.to_ascii_uppercase());
            match &e.kind {
                EntityKind::Text(t) => {
                    used_styles.insert(t.style_name.to_ascii_uppercase());
                }
                EntityKind::MText(m) => {
                    used_styles.insert(m.style_name.to_ascii_uppercase());
                }
                EntityKind::Attrib(a) => {
                    used_styles.insert(a.attr.style_name.to_ascii_uppercase());
                }
                EntityKind::Attdef(a) => {
                    used_styles.insert(a.attr.style_name.to_ascii_uppercase());
                }
                EntityKind::Dimension(d) => {
                    used_dimstyles.insert(d.common.style_name.to_ascii_uppercase());
                }
                EntityKind::Leader(l) => {
                    used_dimstyles.insert(l.style_name.to_ascii_uppercase());
                }
                EntityKind::Tolerance(t) => {
                    used_dimstyles.insert(t.style_name.to_ascii_uppercase());
                }
                _ => {}
            }
        }
        for l in self.layers.iter() {
            if used_layers.contains(&l.name.to_ascii_uppercase()) {
                used_linetypes.insert(l.linetype_name.to_ascii_uppercase());
            }
        }

        let rm_layers: Vec<Handle> = self
            .layers
            .iter()
            .filter(|l| !used_layers.contains(&l.name.to_ascii_uppercase()))
            .map(|l| l.handle)
            .collect();
        for h in rm_layers {
            self.layers.remove(h);
            report.layers_removed += 1;
        }

        let rm_ltypes: Vec<Handle> = self
            .linetypes
            .iter()
            .filter(|lt| !used_linetypes.contains(&lt.name.to_ascii_uppercase()))
            .map(|lt| lt.handle)
            .collect();
        for h in rm_ltypes {
            self.linetypes.remove(h);
            report.linetypes_removed += 1;
        }

        let rm_styles: Vec<Handle> = self
            .text_styles
            .iter()
            .filter(|s| !used_styles.contains(&s.name.to_ascii_uppercase()))
            .map(|s| s.handle)
            .collect();
        for h in rm_styles {
            self.text_styles.remove(h);
            report.text_styles_removed += 1;
        }

        let rm_dims: Vec<Handle> = self
            .dim_styles
            .iter()
            .filter(|d| !used_dimstyles.contains(&d.name.to_ascii_uppercase()))
            .map(|d| d.handle)
            .collect();
        for h in rm_dims {
            self.dim_styles.remove(h);
            report.dim_styles_removed += 1;
        }

        report
    }

    /// Validates database consistency and optionally repairs recoverable issues.
    pub fn audit(&mut self, repair: bool) -> AuditReport {
        let mut report = AuditReport::default();

        // Ensure essential Layer "0" and Block "*Model_Space" exist
        if !self.layers.contains_name("0") {
            report.errors_found += 1;
            report.diagnostics.push(Diagnostic::error(
                "AUDIT_MISSING_LAYER_0",
                "Missing mandatory Layer '0'",
            ));
            if repair {
                self.ensure_layer("0", Color::WHITE);
                report.errors_fixed += 1;
            }
        }
        if !self.blocks.contains_name("*Model_Space") {
            report.errors_found += 1;
            report.diagnostics.push(Diagnostic::error(
                "AUDIT_MISSING_MODEL_SPACE",
                "Missing mandatory block '*Model_Space'",
            ));
            if repair {
                self.ensure_block("*Model_Space", Point3::ZERO);
                report.errors_fixed += 1;
            }
        }

        // Check block entity handle lists for dangling references
        let valid_entity_handles: HashSet<Handle> = self.entities.keys().copied().collect();
        for blk in self.blocks.iter_mut() {
            let before = blk.entity_handles.len();
            let dangling: Vec<Handle> = blk
                .entity_handles
                .iter()
                .copied()
                .filter(|h| !valid_entity_handles.contains(h))
                .collect();
            if !dangling.is_empty() {
                report.errors_found += dangling.len();
                report.diagnostics.push(Diagnostic::warning(
                    "AUDIT_DANGLING_ENTITY_REF",
                    format!(
                        "Block '{}' references {} missing entities",
                        blk.name,
                        dangling.len()
                    ),
                ));
                if repair {
                    blk.entity_handles
                        .retain(|h| valid_entity_handles.contains(h));
                    report.errors_fixed += before - blk.entity_handles.len();
                }
            }
        }

        // Check entities reference existing layers
        let layer0_h = self
            .layers
            .get_by_name("0")
            .map(|l| l.handle)
            .unwrap_or(Handle::NULL);
        let layer_names: HashSet<String> = self
            .layers
            .iter()
            .map(|l| l.name.to_ascii_uppercase())
            .collect();
        for entity in self.entities.values_mut() {
            if !layer_names.contains(&entity.common.layer.to_ascii_uppercase()) {
                report.errors_found += 1;
                report.diagnostics.push(
                    Diagnostic::warning(
                        "AUDIT_MISSING_LAYER",
                        format!(
                            "Entity {} references missing layer '{}'",
                            entity.common.handle, entity.common.layer
                        ),
                    )
                    .with_location(entity.common.handle.to_hex()),
                );
                if repair {
                    entity.common.layer = "0".to_string();
                    entity.common.layer_handle = layer0_h;
                    report.errors_fixed += 1;
                }
            }
        }

        // Verify handseed strictly exceeds all allocated handles
        let max_handle = self
            .entities
            .keys()
            .chain(self.objects.keys())
            .copied()
            .max()
            .unwrap_or(Handle::NULL);
        if self.header.handseed.0 <= max_handle.0 {
            report.errors_found += 1;
            report.diagnostics.push(Diagnostic::warning(
                "AUDIT_HANDSEED_LOW",
                format!(
                    "$HANDSEED ({}) <= max existing handle ({})",
                    self.header.handseed, max_handle
                ),
            ));
            if repair {
                self.handles.observe(max_handle);
                self.sync_handseed();
                report.errors_fixed += 1;
            }
        }

        report
    }
}

/// Immutable view over the entities of a block or space (`*Model_Space`, `*Paper_Space`, or named block).
#[derive(Debug, Clone, Copy)]
pub struct SpaceRef<'a> {
    doc: &'a Document,
    block_handle: Handle,
}

impl<'a> SpaceRef<'a> {
    pub fn block_handle(&self) -> Handle {
        self.block_handle
    }

    pub fn block_record(&self) -> Option<&'a BlockRecord> {
        self.doc.blocks.get(self.block_handle)
    }

    /// Iterates over all entities owned by this block/space in draw order.
    pub fn entities(&self) -> impl Iterator<Item = &'a Entity> + 'a {
        let doc = self.doc;
        let handles: &'a [Handle] = doc
            .blocks
            .get(self.block_handle)
            .map(|b| b.entity_handles.as_slice())
            .unwrap_or(&[]);
        handles.iter().filter_map(move |h| doc.entities.get(h))
    }

    pub fn len(&self) -> usize {
        self.doc
            .blocks
            .get(self.block_handle)
            .map(|b| b.entity_handles.len())
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Mutable view & fluent entity builder over a block or space (`*Model_Space`, `*Paper_Space`, etc.).
pub struct SpaceMut<'a> {
    doc: &'a mut Document,
    block_handle: Handle,
}

impl<'a> SpaceMut<'a> {
    pub fn block_handle(&self) -> Handle {
        self.block_handle
    }

    pub fn document(&self) -> &Document {
        self.doc
    }

    pub fn document_mut(&mut self) -> &mut Document {
        self.doc
    }

    /// Inserts a pre-constructed [`Entity`] into this space, assigning a handle if needed,
    /// and returns a mutable fluent modifier for further styling.
    pub fn add_entity(&mut self, mut entity: Entity) -> EntityMut<'_> {
        let is_pspace = self
            .doc
            .blocks
            .get(self.block_handle)
            .is_some_and(|b| b.is_paper_space());
        entity.common.in_paperspace = is_pspace;

        if entity.common.layer_handle.is_null() {
            let layer_h = self
                .doc
                .layers
                .get_by_name(&entity.common.layer)
                .map(|l| l.handle)
                .unwrap_or_else(|| self.doc.ensure_layer(&entity.common.layer, Color::WHITE));
            entity.common.layer_handle = layer_h;
        }
        if entity.common.linetype_handle.is_null() {
            if let Some(lt) = self.doc.linetypes.get_by_name(&entity.common.linetype) {
                entity.common.linetype_handle = lt.handle;
            }
        }
        let handle = self.doc.insert_entity_raw(entity, self.block_handle);
        EntityMut {
            doc: self.doc,
            handle,
        }
    }

    pub fn add_point(&mut self, position: impl Into<Point3>) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Point(PointEntity {
            position: position.into(),
            ..Default::default()
        })))
    }

    pub fn add_line(
        &mut self,
        start: impl Into<Point3>,
        end: impl Into<Point3>,
    ) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Line(LineEntity {
            start: start.into(),
            end: end.into(),
            ..Default::default()
        })))
    }

    pub fn add_circle(&mut self, center: impl Into<Point3>, radius: f64) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Circle(CircleEntity {
            center: center.into(),
            radius,
            ..Default::default()
        })))
    }

    pub fn add_arc(
        &mut self,
        center: impl Into<Point3>,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Arc(ArcEntity {
            center: center.into(),
            radius,
            start_angle,
            end_angle,
            ..Default::default()
        })))
    }

    pub fn add_ellipse(
        &mut self,
        center: impl Into<Point3>,
        major_axis: impl Into<Vec3>,
        minor_ratio: f64,
        start_param: f64,
        end_param: f64,
    ) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Ellipse(EllipseEntity {
            center: center.into(),
            major_axis: major_axis.into(),
            minor_ratio,
            start_param,
            end_param,
            ..Default::default()
        })))
    }

    pub fn add_lwpolyline(
        &mut self,
        points: impl IntoIterator<Item = LwVertex>,
        closed: bool,
    ) -> EntityMut<'_> {
        let mut lp = LwPolylineEntity {
            vertices: points.into_iter().collect(),
            ..Default::default()
        };
        lp.set_closed(closed);
        self.add_entity(Entity::new(EntityKind::LwPolyline(lp)))
    }

    pub fn add_polyline_2d(
        &mut self,
        points: impl IntoIterator<Item = Point2>,
        closed: bool,
    ) -> EntityMut<'_> {
        let vertices = points
            .into_iter()
            .map(|p| PolylineVertex2D {
                position: p.to_3d(0.0),
                ..Default::default()
            })
            .collect();
        self.add_entity(Entity::new(EntityKind::Polyline2D(Polyline2DEntity {
            flags: u16::from(closed),
            vertices,
            ..Default::default()
        })))
    }

    pub fn add_polyline_3d(
        &mut self,
        points: impl IntoIterator<Item = Point3>,
        closed: bool,
    ) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Polyline3D(Polyline3DEntity {
            flags: if closed { 9 } else { 8 },
            vertices: points.into_iter().collect(),
            ..Default::default()
        })))
    }

    pub fn add_text(
        &mut self,
        position: impl Into<Point3>,
        text: impl Into<String>,
        height: f64,
    ) -> EntityMut<'_> {
        let style_handle = self
            .doc
            .text_styles
            .get_by_name("STANDARD")
            .map(|s| s.handle)
            .unwrap_or(Handle::NULL);
        self.add_entity(Entity::new(EntityKind::Text(TextEntity {
            insertion_point: position.into(),
            value: text.into(),
            height,
            style_handle,
            ..Default::default()
        })))
    }

    pub fn add_mtext(
        &mut self,
        position: impl Into<Point3>,
        text: impl Into<String>,
        height: f64,
        rect_width: f64,
    ) -> EntityMut<'_> {
        let style_handle = self
            .doc
            .text_styles
            .get_by_name("STANDARD")
            .map(|s| s.handle)
            .unwrap_or(Handle::NULL);
        self.add_entity(Entity::new(EntityKind::MText(MTextEntity {
            insertion_point: position.into(),
            value: text.into(),
            text_height: height,
            rect_width,
            style_handle,
            ..Default::default()
        })))
    }

    pub fn add_spline(&mut self, spline: SplineEntity) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Spline(spline)))
    }

    pub fn add_hatch(&mut self, hatch: HatchEntity) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Hatch(hatch)))
    }

    pub fn add_insert(
        &mut self,
        block_name: impl Into<String>,
        position: impl Into<Point3>,
    ) -> EntityMut<'_> {
        let name = block_name.into();
        let block_handle = self
            .doc
            .blocks
            .get_by_name(&name)
            .map(|b| b.handle)
            .unwrap_or(Handle::NULL);
        self.add_entity(Entity::new(EntityKind::Insert(InsertEntity {
            block_name: name,
            block_handle,
            position: position.into(),
            ..Default::default()
        })))
    }

    pub fn add_solid(&mut self, corners: [Point2; 4]) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Solid(SolidEntity {
            corners,
            ..Default::default()
        })))
    }

    pub fn add_face3d(&mut self, corners: [Point3; 4]) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Face3D(Face3DEntity {
            corners,
            invisible_edges: 0,
        })))
    }

    pub fn add_dimension(&mut self, dim: DimensionEntity) -> EntityMut<'_> {
        self.add_entity(Entity::new(EntityKind::Dimension(dim)))
    }
}

/// Fluent mutable reference to an entity already inserted in a [`Document`].
pub struct EntityMut<'a> {
    doc: &'a mut Document,
    handle: Handle,
}

impl<'a> EntityMut<'a> {
    /// Returns the allocated database handle of this entity.
    pub fn handle(&self) -> Handle {
        self.handle
    }

    pub fn layer(self, name: impl Into<String>) -> Self {
        let name = name.into();
        let lh = self.doc.ensure_layer(&name, Color::WHITE);
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.layer = name;
            e.common.layer_handle = lh;
        }
        self
    }

    pub fn color(self, color: Color) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.color = color;
        }
        self
    }

    pub fn lineweight(self, lineweight: LineWeight) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.lineweight = lineweight;
        }
        self
    }

    pub fn transparency(self, transparency: Transparency) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.transparency = transparency;
        }
        self
    }

    pub fn linetype(self, linetype: impl Into<String>) -> Self {
        let lt_name = linetype.into();
        let lth = self
            .doc
            .linetypes
            .get_by_name(&lt_name)
            .map(|l| l.handle)
            .unwrap_or(Handle::NULL);
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.linetype = lt_name;
            e.common.linetype_handle = lth;
        }
        self
    }

    pub fn linetype_scale(self, scale: f64) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.linetype_scale = scale;
        }
        self
    }

    pub fn invisible(self, hidden: bool) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            e.common.invisible = hidden;
        }
        self
    }

    pub fn extrusion(self, normal: Vec3) -> Self {
        if let Some(e) = self.doc.entities.get_mut(&self.handle) {
            let n = normal.normalized_or_z();
            match &mut e.kind {
                EntityKind::Point(p) => p.extrusion = n,
                EntityKind::Line(l) => l.extrusion = n,
                EntityKind::Circle(c) => c.extrusion = n,
                EntityKind::Arc(a) => a.extrusion = n,
                EntityKind::Ellipse(el) => el.extrusion = n,
                EntityKind::Solid(s) => s.extrusion = n,
                EntityKind::Trace(t) => t.extrusion = n,
                EntityKind::LwPolyline(lp) => lp.extrusion = n,
                EntityKind::Polyline2D(p) => p.extrusion = n,
                EntityKind::Text(t) => t.extrusion = n,
                EntityKind::MText(m) => m.extrusion = n,
                EntityKind::Insert(i) => i.extrusion = n,
                EntityKind::Hatch(h) => h.extrusion = n,
                _ => {}
            }
        }
        self
    }
}

/// Computes `cols x rows` world transform matrices for an `INSERT` / `MINSERT`.
pub(crate) fn insert_grid_matrices(ins: &InsertEntity, block_origin: Point3) -> Vec<Mat4> {
    let ocs = Ocs::from_normal(ins.extrusion);
    let ins_wcs = ocs.ocs_to_wcs(ins.position);
    let ocs_mat = ocs.to_mat4();
    let cols = ins.columns.max(1);
    let rows = ins.rows.max(1);

    let rot = Mat4::rotation_z(ins.rotation);
    let scl = Mat4::scale(ins.scale.x, ins.scale.y, ins.scale.z);
    let orig = Mat4::translation(-block_origin.x, -block_origin.y, -block_origin.z);
    let local_base = rot * scl * orig;

    let mut matrices = Vec::with_capacity((cols as usize) * (rows as usize));
    for r in 0..rows {
        for c in 0..cols {
            let grid_offset = Vec3::new(
                (c as f64) * ins.column_spacing,
                (r as f64) * ins.row_spacing,
                0.0,
            );
            let offset_wcs = ocs_mat.transform_vector(rot.transform_vector(grid_offset));
            let tr = Mat4::translation(
                ins_wcs.x + offset_wcs.x,
                ins_wcs.y + offset_wcs.y,
                ins_wcs.z + offset_wcs.z,
            );
            matrices.push(tr * ocs_mat * local_base);
        }
    }
    matrices
}

/// Converts a DXF/DWG bulge segment between `p1` and `p2` into `(center, radius, start_angle, end_angle)`.
pub fn bulge_to_arc_params(p1: Point2, p2: Point2, bulge: f64) -> (Point2, f64, f64, f64) {
    let theta = 4.0 * bulge.atan();
    let chord = Vec3::new(p2.x - p1.x, p2.y - p1.y, 0.0);
    let chord_len = (chord.x * chord.x + chord.y * chord.y).sqrt();
    if chord_len < 1e-12 || theta.abs() < 1e-12 {
        return (Point2::new((p1.x + p2.x) * 0.5, (p1.y + p2.y) * 0.5), 0.0, 0.0, 0.0);
    }
    let radius = (chord_len / (2.0 * (theta * 0.5).sin())).abs();
    let factor = (1.0 / bulge - bulge) * 0.25;
    let cx = 0.5 * (p1.x + p2.x) - factor * (p2.y - p1.y);
    let cy = 0.5 * (p1.y + p2.y) + factor * (p2.x - p1.x);
    let center = Point2::new(cx, cy);
    let a1 = (p1.y - cy).atan2(p1.x - cx);
    let mut a2 = (p2.y - cy).atan2(p2.x - cx);
    if bulge > 0.0 {
        while a2 <= a1 {
            a2 += std::f64::consts::TAU;
        }
        (center, radius, a1, a2)
    } else {
        let mut s = a2;
        while a1 <= s {
            s -= std::f64::consts::TAU;
        }
        (center, radius, s, a1)
    }
}

/// Transforms an entity by a WCS homogeneous 4x4 matrix `mat`.
pub fn apply_matrix_to_entity(entity: &mut Entity, mat: Mat4) {
    let xform_ocs_plane = |p_ocs: Point3, extr: Vec3| -> (Point3, Vec3) {
        let old_ocs = Ocs::from_normal(extr);
        let wcs = mat.transform_point(old_ocs.ocs_to_wcs(p_ocs));
        let new_extr = mat.transform_vector(extr).normalized_or_z();
        let new_ocs = Ocs::from_normal(new_extr);
        (new_ocs.wcs_to_ocs(wcs), new_extr)
    };
    let approx_uniform_scale = || -> f64 {
        let sx = mat.transform_vector(Vec3::X_AXIS).length();
        let sy = mat.transform_vector(Vec3::Y_AXIS).length();
        0.5 * (sx + sy)
    };

    match &mut entity.kind {
        EntityKind::Point(p) => {
            p.position = mat.transform_point(p.position);
            p.extrusion = mat.transform_vector(p.extrusion).normalized_or_z();
        }
        EntityKind::Line(l) => {
            l.start = mat.transform_point(l.start);
            l.end = mat.transform_point(l.end);
            l.extrusion = mat.transform_vector(l.extrusion).normalized_or_z();
        }
        EntityKind::Circle(c) => {
            let (nc, ne) = xform_ocs_plane(c.center, c.extrusion);
            c.center = nc;
            c.extrusion = ne;
            c.radius *= approx_uniform_scale();
        }
        EntityKind::Arc(a) => {
            let old_ocs = Ocs::from_normal(a.extrusion);
            let p_start = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(
                a.center.x + a.radius * a.start_angle.cos(),
                a.center.y + a.radius * a.start_angle.sin(),
                a.center.z,
            )));
            let p_end = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(
                a.center.x + a.radius * a.end_angle.cos(),
                a.center.y + a.radius * a.end_angle.sin(),
                a.center.z,
            )));
            let (nc, ne) = xform_ocs_plane(a.center, a.extrusion);
            let new_ocs = Ocs::from_normal(ne);
            let s_ocs = new_ocs.wcs_to_ocs(p_start);
            let e_ocs = new_ocs.wcs_to_ocs(p_end);
            a.center = nc;
            a.extrusion = ne;
            a.radius *= approx_uniform_scale();
            a.start_angle = (s_ocs.y - nc.y).atan2(s_ocs.x - nc.x);
            a.end_angle = (e_ocs.y - nc.y).atan2(e_ocs.x - nc.x);
        }
        EntityKind::Ellipse(e) => {
            e.center = mat.transform_point(e.center);
            e.major_axis = mat.transform_vector(e.major_axis);
            e.extrusion = mat.transform_vector(e.extrusion).normalized_or_z();
        }
        EntityKind::Ray(r) => {
            r.base_point = mat.transform_point(r.base_point);
            r.direction = mat.transform_vector(r.direction).normalized_or_z();
        }
        EntityKind::XLine(x) => {
            x.base_point = mat.transform_point(x.base_point);
            x.direction = mat.transform_vector(x.direction).normalized_or_z();
        }
        EntityKind::Solid(s) => {
            let old_ocs = Ocs::from_normal(s.extrusion);
            let ne = mat.transform_vector(s.extrusion).normalized_or_z();
            let new_ocs = Ocs::from_normal(ne);
            let mut new_z = s.elevation;
            for c in &mut s.corners {
                let wp = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(c.x, c.y, s.elevation)));
                let op = new_ocs.wcs_to_ocs(wp);
                c.x = op.x;
                c.y = op.y;
                new_z = op.z;
            }
            s.elevation = new_z;
            s.extrusion = ne;
        }
        EntityKind::Trace(t) => {
            let old_ocs = Ocs::from_normal(t.extrusion);
            let ne = mat.transform_vector(t.extrusion).normalized_or_z();
            let new_ocs = Ocs::from_normal(ne);
            let mut new_z = t.elevation;
            for c in &mut t.corners {
                let wp = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(c.x, c.y, t.elevation)));
                let op = new_ocs.wcs_to_ocs(wp);
                c.x = op.x;
                c.y = op.y;
                new_z = op.z;
            }
            t.elevation = new_z;
            t.extrusion = ne;
        }
        EntityKind::Face3D(f) => {
            for c in &mut f.corners {
                *c = mat.transform_point(*c);
            }
        }
        EntityKind::LwPolyline(lp) => {
            let old_ocs = Ocs::from_normal(lp.extrusion);
            let ne = mat.transform_vector(lp.extrusion).normalized_or_z();
            let new_ocs = Ocs::from_normal(ne);
            let mut new_elev = lp.elevation;
            for v in &mut lp.vertices {
                let wp = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(v.x, v.y, lp.elevation)));
                let op = new_ocs.wcs_to_ocs(wp);
                v.x = op.x;
                v.y = op.y;
                new_elev = op.z;
            }
            lp.elevation = new_elev;
            lp.extrusion = ne;
        }
        EntityKind::Polyline2D(p2) => {
            let old_ocs = Ocs::from_normal(p2.extrusion);
            let ne = mat.transform_vector(p2.extrusion).normalized_or_z();
            let new_ocs = Ocs::from_normal(ne);
            for v in &mut p2.vertices {
                let wp = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(
                    v.position.x,
                    v.position.y,
                    p2.elevation,
                )));
                v.position = new_ocs.wcs_to_ocs(wp);
            }
            if let Some(first) = p2.vertices.first() {
                p2.elevation = first.position.z;
            }
            p2.extrusion = ne;
        }
        EntityKind::Polyline3D(p3) => {
            for v in &mut p3.vertices {
                *v = mat.transform_point(*v);
            }
        }
        EntityKind::PolygonMesh(pm) => {
            for v in &mut pm.vertices {
                *v = mat.transform_point(*v);
            }
        }
        EntityKind::PolyfaceMesh(pf) => {
            for v in &mut pf.vertices {
                *v = mat.transform_point(*v);
            }
        }
        EntityKind::Spline(s) => {
            for p in &mut s.control_points {
                *p = mat.transform_point(*p);
            }
            for p in &mut s.fit_points {
                *p = mat.transform_point(*p);
            }
            s.normal = mat.transform_vector(s.normal).normalized_or_z();
        }
        EntityKind::Text(t) => {
            let old_ocs = Ocs::from_normal(t.extrusion);
            let dir_x = Vec3::new(t.rotation.cos(), t.rotation.sin(), 0.0);
            let dir_w = mat.transform_vector(old_ocs.to_mat4().transform_vector(dir_x));
            let (np, ne) = xform_ocs_plane(t.insertion_point, t.extrusion);
            let new_ocs = Ocs::from_normal(ne);
            let new_dir = new_ocs.wcs_to_ocs(Point3::new(dir_w.x, dir_w.y, dir_w.z));
            t.insertion_point = np;
            t.extrusion = ne;
            t.height *= approx_uniform_scale();
            t.rotation = new_dir.y.atan2(new_dir.x);
            if let Some(ap) = t.alignment_point {
                let (nap, _) = xform_ocs_plane(ap, t.extrusion);
                t.alignment_point = Some(nap);
            }
        }
        EntityKind::MText(m) => {
            m.insertion_point = mat.transform_point(m.insertion_point);
            m.x_axis_dir = mat.transform_vector(m.x_axis_dir).normalized_or_z();
            m.extrusion = mat.transform_vector(m.extrusion).normalized_or_z();
            m.text_height *= approx_uniform_scale();
        }
        EntityKind::Insert(i) => {
            let (np, ne) = xform_ocs_plane(i.position, i.extrusion);
            i.position = np;
            i.extrusion = ne;
            let s = approx_uniform_scale();
            i.scale = Vec3::new(i.scale.x * s, i.scale.y * s, i.scale.z * s);
        }
        EntityKind::Leader(l) => {
            for v in &mut l.vertices {
                *v = mat.transform_point(*v);
            }
        }
        EntityKind::MLine(m) => {
            m.start_point = mat.transform_point(m.start_point);
            for v in &mut m.vertices {
                v.position = mat.transform_point(v.position);
            }
        }
        EntityKind::Mesh(m) => {
            for v in &mut m.vertices {
                *v = mat.transform_point(*v);
            }
        }
        EntityKind::Shape(s) => {
            let (np, ne) = xform_ocs_plane(s.position, s.extrusion);
            s.position = np;
            s.extrusion = ne;
            s.size *= approx_uniform_scale();
        }
        EntityKind::Image(img) | EntityKind::Wipeout(img) => {
            img.insertion_point = mat.transform_point(img.insertion_point);
            img.u_vector = mat.transform_vector(img.u_vector);
            img.v_vector = mat.transform_vector(img.v_vector);
        }
        EntityKind::Hatch(h) => {
            let old_ocs = Ocs::from_normal(h.extrusion);
            let ne = mat.transform_vector(h.extrusion).normalized_or_z();
            let new_ocs = Ocs::from_normal(ne);
            let xform_p2 = |p: Point2| -> Point2 {
                let wp = mat.transform_point(old_ocs.ocs_to_wcs(Point3::new(p.x, p.y, h.elevation)));
                let op = new_ocs.wcs_to_ocs(wp);
                Point2::new(op.x, op.y)
            };
            for lp in &mut h.loops {
                for v in &mut lp.polyline_vertices {
                    let np = xform_p2(Point2::new(v.x, v.y));
                    v.x = np.x;
                    v.y = np.y;
                }
                for edge in &mut lp.edges {
                    match edge {
                        HatchEdge::Line { start, end } => {
                            *start = xform_p2(*start);
                            *end = xform_p2(*end);
                        }
                        HatchEdge::Arc { center, radius, .. } => {
                            *center = xform_p2(*center);
                            *radius *= approx_uniform_scale();
                        }
                        HatchEdge::Ellipse { center, .. } => {
                            *center = xform_p2(*center);
                        }
                        HatchEdge::Spline {
                            control_points,
                            fit_points,
                            ..
                        } => {
                            for p in control_points {
                                *p = xform_p2(*p);
                            }
                            for p in fit_points {
                                *p = xform_p2(*p);
                            }
                        }
                    }
                }
            }
            h.extrusion = ne;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tessellate::{tessellate_document, TessellationOptions};

    #[test]
    fn document_builders_transform_explode_purge_audit() {
        let mut doc = Document::new(CadVersion::R2018);
        assert!(doc.layers.contains_name("0"));
        assert!(doc.blocks.contains_name("*Model_Space"));
        assert!(doc.blocks.contains_name("*Paper_Space"));

        // Add unused layer & unused block for purge test
        doc.ensure_layer("UNUSED_LAYER", Color::CYAN);
        doc.create_block("UNUSED_BLOCK", Point3::ZERO)
            .add_line((0.0, 0.0, 0.0), (1.0, 1.0, 0.0));

        // Create referenced block with ByBlock color
        doc.create_block("SYM_CROSS", Point3::ZERO)
            .add_line((-1.0, 0.0, 0.0), (1.0, 0.0, 0.0))
            .color(Color::ByBlock);
        doc.block_mut("SYM_CROSS")
            .unwrap()
            .add_line((0.0, -1.0, 0.0), (0.0, 1.0, 0.0))
            .color(Color::ByBlock);

        // Insert 2x2 grid into model space
        let mut ins = InsertEntity {
            block_name: "SYM_CROSS".to_string(),
            position: Point3::new(10.0, 20.0, 0.0),
            scale: Vec3::new(2.0, 2.0, 2.0),
            columns: 2,
            rows: 2,
            column_spacing: 5.0,
            row_spacing: 5.0,
            ..Default::default()
        };
        ins.block_handle = doc.blocks.get_by_name("SYM_CROSS").unwrap().handle;
        let ins_h = {
            let mut ms = doc.model_space_mut();
            ms.add_entity(Entity::new(EntityKind::Insert(ins)))
                .layer("WALLS")
                .color(Color::RED)
                .handle()
        };

        // Also add bulged LwPolyline and tilted Circle
        let poly_h = {
            let mut ms = doc.model_space_mut();
            ms.add_lwpolyline(
                [
                    LwVertex::with_bulge(0.0, 0.0, 1.0),
                    LwVertex::new(10.0, 0.0),
                ],
                false,
            )
            .handle()
        };

        let cir_h = {
            let mut ms = doc.model_space_mut();
            ms.add_circle((0.0, 0.0, 5.0), 3.0)
                .extrusion(Vec3::new(0.0, 1.0, 1.0))
                .handle()
        };

        // Check tessellation + bounding box before explode
        let scene = tessellate_document(&doc, &TessellationOptions::default());
        assert!(!scene.paths.is_empty());
        assert!(scene.bounds.is_some());
        let bbox = doc.bounding_box().unwrap();
        assert!(bbox.size().x > 10.0);

        // Transform tilted circle
        doc.transform_entity(cir_h, Mat4::translation(100.0, 0.0, 0.0))
            .unwrap();
        let cir = match &doc.entity(cir_h).unwrap().kind {
            EntityKind::Circle(c) => c.clone(),
            _ => unreachable!(),
        };
        let cir_wcs = Ocs::from_normal(cir.extrusion).ocs_to_wcs(cir.center);
        assert!(cir_wcs.x > 95.0);

        // Explode MINSERT (2x2 grid * 2 lines = 8 new lines)
        let exploded_ins = doc.explode_entity(ins_h).unwrap();
        assert_eq!(exploded_ins.len(), 8);
        assert!(doc.entity(ins_h).is_none());
        // Inherited ByBlock -> RED
        assert_eq!(doc.entity(exploded_ins[0]).unwrap().common.color, Color::RED);

        // Explode bulged polyline into Arc
        let exploded_poly = doc.explode_entity(poly_h).unwrap();
        assert_eq!(exploded_poly.len(), 1);
        assert!(matches!(
            doc.entity(exploded_poly[0]).unwrap().kind,
            EntityKind::Arc(_)
        ));

        // Purge unused items (both UNUSED_BLOCK and now-unreferenced SYM_CROSS)
        let purge = doc.purge();
        assert_eq!(purge.blocks_removed, 2);
        assert!(purge.layers_removed >= 1);

        // Audit clean document
        let audit = doc.audit(true);
        assert_eq!(audit.errors_found, 0);
    }
}
