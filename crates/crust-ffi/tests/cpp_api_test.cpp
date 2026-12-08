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

    // Move semantics check
    crust::Document moved = std::move(round);
    assert(moved.entity_count() == 4);

    std::cout << "C++17 RAII wrapper tests passed!\n";
    return 0;
}
