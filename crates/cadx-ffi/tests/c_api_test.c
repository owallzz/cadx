#include "../include/cadx.h"

#include <assert.h>
#include <stdio.h>
#include <string.h>

int main(void) {
    CadxDocument* doc = cadx_doc_new("R2018");
    assert(doc != NULL);

    char* ver = cadx_doc_version_code(doc);
    assert(ver != NULL);
    assert(strcmp(ver, "AC1032") == 0);
    cadx_string_free(ver);

    assert(cadx_doc_add_layer(doc, "WALLS", 1) == 0);
    assert(cadx_doc_add_line(doc, 0.0, 0.0, 0.0, 50.0, 0.0, 0.0, "WALLS") == 0);
    assert(cadx_doc_add_circle(doc, 25.0, 15.0, 0.0, 8.0, "WALLS") == 0);
    assert(cadx_doc_add_text(doc, 5.0, 5.0, 0.0, "C API Test", 2.5, "WALLS") == 0);

    const double poly_pts[8] = {0.0, 0.0, 10.0, 0.0, 10.0, 10.0, 0.0, 10.0};
    assert(cadx_doc_add_lwpolyline(doc, poly_pts, 4, true, "WALLS") == 0);
    assert(cadx_doc_entity_count(doc) == 4);
    assert(cadx_doc_translate_all(doc, 5.0, 5.0, 0.0) == 0);

    CadxBytes dwg = cadx_doc_to_bytes(doc, Dwg, "R2018");
    assert(dwg.data != NULL && dwg.len > 64);

    char* fmt = cadx_detect_format(dwg.data, dwg.len);
    assert(fmt != NULL && strstr(fmt, "DWG R2018") != NULL);
    cadx_string_free(fmt);

    CadxDocument* rt = cadx_doc_from_bytes(dwg.data, dwg.len, NULL);
    assert(rt != NULL);
    assert(cadx_doc_entity_count(rt) == 4);

    char* svg = cadx_doc_to_svg(rt, true, 800.0, 600.0);
    assert(svg != NULL && strstr(svg, "<svg") != NULL);
    cadx_string_free(svg);

    char* geo = cadx_doc_to_geojson(rt);
    assert(geo != NULL && strstr(geo, "FeatureCollection") != NULL);
    cadx_string_free(geo);

    char* audit = cadx_doc_audit_json(rt, true);
    assert(audit != NULL && strstr(audit, "\"errors_found\":0") != NULL);
    cadx_string_free(audit);

    char* layouts = cadx_doc_list_layouts_json(rt);
    assert(layouts != NULL && strstr(layouts, "\"Model\"") != NULL);
    cadx_string_free(layouts);

    CadxBytes pdf = cadx_doc_plot(rt, "{\"format\":\"pdf\",\"paper\":\"A4\"}");
    assert(pdf.data != NULL && pdf.len > 128);
    assert(memcmp(pdf.data, "%PDF-1.4", 8) == 0);
    cadx_bytes_free(pdf);

    CadxBytes png = cadx_doc_plot(rt, "{\"format\":\"png\",\"dpi\":120}");
    assert(png.data != NULL && png.len > 64);
    assert((unsigned char)png.data[0] == 0x89 && memcmp(png.data + 1, "PNG", 3) == 0);
    cadx_bytes_free(png);

    const char* custom_ctb =
        "description=\"C FFI CTB\"\nplot_style{\n 0{\n name=\"Color_1\"\n color=16711680\n }\n}\n";
    CadxBytes svg_plot = cadx_doc_plot_with_ctb(
        rt, "{\"format\":\"svg\"}", (const uint8_t*)custom_ctb, strlen(custom_ctb));
    assert(svg_plot.data != NULL && svg_plot.len > 64);
    cadx_bytes_free(svg_plot);

    cadx_bytes_free(dwg);
    cadx_doc_free(rt);
    cadx_doc_free(doc);

    printf("C ABI FFI tests passed!\n");
    return 0;
}
