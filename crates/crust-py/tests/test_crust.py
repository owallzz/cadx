import json
from pathlib import Path
import pytest
from crust_cad import CadDocument, detect_format


def test_dwg_dxf_roundtrip_and_export(tmp_path: Path) -> None:
    doc = CadDocument("R2018")
    assert doc.version == "AC1032"

    doc.add_layer("FRAME", 2)
    doc.add_line((0.0, 0.0, 0.0), (100.0, 0.0, 0.0), layer="FRAME")
    doc.add_circle((50.0, 50.0, 0.0), 12.0, layer="FRAME")
    poly_h = doc.add_lwpolyline([(0.0, 0.0), (10.0, 0.0), (10.0, 10.0)], closed=True)
    doc.add_text((5.0, 5.0, 0.0), "Python CAD", 3.0)

    assert doc.entity_count == 4
    exploded = doc.explode_entity(poly_h)
    assert len(exploded) == 3
    assert doc.entity_count == 6

    dwg_bytes = doc.to_dwg("R2018")
    assert "DWG R2018" in detect_format(dwg_bytes)

    rt = CadDocument.from_bytes(dwg_bytes)
    assert rt.entity_count == 6
    assert "FRAME" in rt.layer_names()

    svg = rt.to_svg(light_bg=True)
    assert "<svg" in svg
    geo = json.loads(rt.to_geojson())
    assert geo["type"] == "FeatureCollection"

    out_path = tmp_path / "sample.dxf"
    rt.save_file(str(out_path), format="dxf", version="R2013")
    reloaded = CadDocument.from_file(str(out_path))
    assert reloaded.entity_count == 6

    layouts = json.loads(reloaded.list_layouts_json())
    assert any(l["name"] == "Model" for l in layouts)
    pdf = reloaded.plot(json.dumps({"format": "pdf", "paper": "A4"}))
    assert pdf.startswith(b"%PDF-1.4")
    png = reloaded.plot(json.dumps({"format": "png", "dpi": 120}))
    assert png.startswith(b"\x89PNG")
    svg_plot = reloaded.plot(json.dumps({"format": "svg", "plotStyle": "monochrome"}))
    assert b"<svg" in svg_plot
    hpgl = reloaded.plot(json.dumps({"format": "hpgl2"}))
    assert hpgl.startswith(b"IN;")
