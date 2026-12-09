#include "../include/crust.hpp"

#include <cassert>
#include <iostream>
#include <string>
#include <vector>

int main() {
    crust::Document doc("R2018");
    assert(doc.version_code() == "AC1032");

    doc.add_layer("BEAMS", 3);
    doc.add_line(0.0, 0.0, 0.0, 120.0, 40.0, 0.0, "BEAMS");
    doc.add_circle(60.0, 20.0, 0.0, 15.0, "BEAMS");
    doc.add_lwpolyline({0.0, 0.0, 20.0, 0.0, 20.0, 20.0}, true, "BEAMS");
    doc.add_text(10.0, 10.0, 0.0, "C++17 RAII Wrapper", 3.0, "BEAMS");
    assert(doc.entity_count() == 4);

    const auto dwg_bytes = doc.to_bytes(crust::Format::Dwg, "R2018");
    assert(crust::detect_format(dwg_bytes).find("DWG R2018") != std::string::npos);

    const auto dxf_bytes = doc.to_bytes(crust::Format::DxfAscii, "R2013");
    assert(crust::detect_format(dxf_bytes).find("DXF (ASCII) R2013") != std::string::npos);

    auto round = crust::Document::from_bytes(dwg_bytes);
    assert(round.entity_count() == 4);

    const std::string svg = round.to_svg(true, 1024.0, 768.0);
    assert(svg.find("<svg") != std::string::npos);

    const std::string geo = round.to_geojson();
    assert(geo.find("FeatureCollection") != std::string::npos);

    const std::string tess = round.tessellate_json(64);
    assert(tess.find("paths") != std::string::npos);

    const std::string layouts = round.list_layouts_json();
    assert(layouts.find("Model") != std::string::npos);

    const auto pdf = round.plot(R"({"format":"pdf","paper":"A3","orientation":"landscape"})");
    assert(pdf.size() > 128 && std::string(pdf.begin(), pdf.begin() + 8) == "%PDF-1.4");

    const auto hpgl = round.plot(R"({"format":"hpgl2"})");
    assert(hpgl.size() > 16 && hpgl[0] == 'I' && hpgl[1] == 'N');

    const std::string ctb = "description=\"C++ CTB\"\nplot_style{\n 0{\n name=\"Color_1\"\n }\n}\n";
    const std::vector<std::uint8_t> ctb_bytes(ctb.begin(), ctb.end());
    const auto png = round.plot_with_ctb(R"({"format":"png","dpi":120})", ctb_bytes);
    assert(png.size() > 64 && png[0] == 0x89 && png[1] == 'P' && png[2] == 'N' && png[3] == 'G');

    // Move semantics check
    crust::Document moved = std::move(round);
    assert(moved.entity_count() == 4);

    std::cout << "C++17 RAII wrapper tests passed!\n";
    return 0;
}
