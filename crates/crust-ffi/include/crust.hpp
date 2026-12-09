#pragma once

#include "crust.h"

#include <cstdint>
#include <cstring>
#include <memory>
#include <stdexcept>
#include <string>
#include <string_view>
#include <vector>

namespace crust {

/// Exception thrown when an underlying C FFI call fails.
class Error : public std::runtime_error {
public:
    explicit Error(const std::string& msg) : std::runtime_error(msg) {}
};

namespace detail {
inline std::string take_last_error(const char* fallback) {
    const char* err = ::crust_last_error();
    return err ? std::string(err) : std::string(fallback);
}

inline std::string take_owned_string(char* ptr, const char* fallback_err) {
    if (!ptr) {
        throw Error(take_last_error(fallback_err));
    }
    std::string out(ptr);
    ::crust_string_free(ptr);
    return out;
}

inline std::vector<std::uint8_t> take_owned_bytes(CrustBytes buf, const char* fallback_err) {
    if (!buf.data && buf.len == 0) {
        const char* err = ::crust_last_error();
        if (err) {
            throw Error(std::string(err));
        }
        return {};
    }
    if (!buf.data) {
        throw Error(take_last_error(fallback_err));
    }
    std::vector<std::uint8_t> out(buf.data, buf.data + buf.len);
    ::crust_bytes_free(buf);
    return out;
}
} // namespace detail

/// Target CAD file format for C++ serialization calls.
enum class Format {
    Dwg = 0,
    DxfAscii = 1,
    DxfBinary = 2,
};

/// Inspects raw CAD bytes and returns `"DWG ..."`, `"DXF (ASCII) ..."`, or `"DXF (Binary) ..."`.
inline std::string detect_format(const std::uint8_t* data, std::size_t len) {
    return detail::take_owned_string(::crust_detect_format(data, len), "format detection failed");
}

inline std::string detect_format(const std::vector<std::uint8_t>& bytes) {
    return detect_format(bytes.data(), bytes.size());
}

/// RAII C++17 wrapper over [`CrustDocument`] with move semantics and automatic cleanup.
class Document {
public:
    /// Creates an empty CAD drawing targeting `version_code` (e.g. `"R2018"`, `"AC1032"`).
    explicit Document(const std::string& version_code = "R2018")
        : ptr_(::crust_doc_new(version_code.empty() ? nullptr : version_code.c_str()),
               &::crust_doc_free) {
        if (!ptr_) {
            throw Error(detail::take_last_error("crust_doc_new failed"));
        }
    }

    /// Auto-detects DWG, ASCII DXF, or Binary DXF bytes and decodes into a `Document`.
    static Document from_bytes(const std::uint8_t* data, std::size_t len,
                               const char* password = nullptr) {
        CrustDocument* raw = ::crust_doc_from_bytes(data, len, password);
        if (!raw) {
            throw Error(detail::take_last_error("crust_doc_from_bytes failed"));
        }
        return Document(raw);
    }

    static Document from_bytes(const std::vector<std::uint8_t>& bytes,
                               const char* password = nullptr) {
        return from_bytes(bytes.data(), bytes.size(), password);
    }

    /// Reads a `.dwg` or `.dxf` file from disk.
    static Document from_file(const std::string& path, const char* password = nullptr) {
        CrustDocument* raw = ::crust_doc_from_file(path.c_str(), password);
        if (!raw) {
            throw Error(detail::take_last_error("crust_doc_from_file failed"));
        }
        return Document(raw);
    }

    std::string version_code() const {
        return detail::take_owned_string(::crust_doc_version_code(ptr_.get()),
                                         "crust_doc_version_code failed");
    }

    std::size_t entity_count() const noexcept { return ::crust_doc_entity_count(ptr_.get()); }
    std::size_t layer_count() const noexcept { return ::crust_doc_layer_count(ptr_.get()); }

    void add_layer(const std::string& name, std::uint8_t aci = 7) {
        if (::crust_doc_add_layer(ptr_.get(), name.c_str(), aci) != 0) {
            throw Error(detail::take_last_error("crust_doc_add_layer failed"));
        }
    }

    void add_line(double x1, double y1, double z1, double x2, double y2, double z2,
                  const char* layer = nullptr) {
        if (::crust_doc_add_line(ptr_.get(), x1, y1, z1, x2, y2, z2, layer) != 0) {
            throw Error(detail::take_last_error("crust_doc_add_line failed"));
        }
    }

    void add_circle(double cx, double cy, double cz, double radius,
                    const char* layer = nullptr) {
        if (::crust_doc_add_circle(ptr_.get(), cx, cy, cz, radius, layer) != 0) {
            throw Error(detail::take_last_error("crust_doc_add_circle failed"));
        }
    }

    void add_text(double x, double y, double z, const std::string& text, double height,
                  const char* layer = nullptr) {
        if (::crust_doc_add_text(ptr_.get(), x, y, z, text.c_str(), height, layer) != 0) {
            throw Error(detail::take_last_error("crust_doc_add_text failed"));
        }
    }

    void add_lwpolyline(const std::vector<double>& xy_flat, bool closed = true,
                        const char* layer = nullptr) {
        if (xy_flat.size() % 2 != 0) {
            throw Error("xy_flat must have an even number of coordinates");
        }
        if (::crust_doc_add_lwpolyline(ptr_.get(), xy_flat.data(), xy_flat.size() / 2, closed,
                                       layer) != 0) {
            throw Error(detail::take_last_error("crust_doc_add_lwpolyline failed"));
        }
    }

    void translate_all(double dx, double dy, double dz) {
        if (::crust_doc_translate_all(ptr_.get(), dx, dy, dz) != 0) {
            throw Error(detail::take_last_error("crust_doc_translate_all failed"));
        }
    }

    int purge() {
        int removed = ::crust_doc_purge(ptr_.get());
        if (removed < 0) {
            throw Error(detail::take_last_error("crust_doc_purge failed"));
        }
        return removed;
    }

    std::string audit_json(bool repair = false) {
        return detail::take_owned_string(::crust_doc_audit_json(ptr_.get(), repair),
                                         "crust_doc_audit_json failed");
    }

    std::string summary_json() const {
        return detail::take_owned_string(::crust_doc_summary_json(ptr_.get()),
                                         "crust_doc_summary_json failed");
    }

    std::string tessellate_json(std::size_t curve_segments = 64) const {
        return detail::take_owned_string(::crust_doc_tessellate_json(ptr_.get(), curve_segments),
                                         "crust_doc_tessellate_json failed");
    }

    std::string list_layouts_json() const {
        return detail::take_owned_string(::crust_doc_list_layouts_json(ptr_.get()),
                                         "crust_doc_list_layouts_json failed");
    }

    std::vector<std::uint8_t> plot(const std::string& options_json = "{}") const {
        return detail::take_owned_bytes(
            ::crust_doc_plot(ptr_.get(), options_json.empty() ? nullptr : options_json.c_str()),
            "crust_doc_plot failed");
    }

    std::vector<std::uint8_t> plot_with_ctb(const std::string& options_json,
                                            const std::vector<std::uint8_t>& ctb_bytes) const {
        return detail::take_owned_bytes(
            ::crust_doc_plot_with_ctb(
                ptr_.get(),
                options_json.empty() ? nullptr : options_json.c_str(),
                ctb_bytes.empty() ? nullptr : ctb_bytes.data(),
                ctb_bytes.size()),
            "crust_doc_plot_with_ctb failed");
    }

    std::string to_svg(bool light_bg = false, double width = 1024.0,
                       double height = 768.0) const {
        return detail::take_owned_string(
            ::crust_doc_to_svg(ptr_.get(), light_bg, width, height), "crust_doc_to_svg failed");
    }

    std::string to_geojson() const {
        return detail::take_owned_string(::crust_doc_to_geojson(ptr_.get()),
                                         "crust_doc_to_geojson failed");
    }

    std::vector<std::uint8_t> to_bytes(Format fmt, const char* version_code = nullptr) const {
        return detail::take_owned_bytes(
            ::crust_doc_to_bytes(ptr_.get(), static_cast<CrustFormat>(fmt), version_code),
            "crust_doc_to_bytes failed");
    }

    void save_file(const std::string& path, Format fmt,
                   const char* version_code = nullptr) const {
        if (::crust_doc_save_file(ptr_.get(), path.c_str(), static_cast<CrustFormat>(fmt),
                                  version_code) != 0) {
            throw Error(detail::take_last_error("crust_doc_save_file failed"));
        }
    }

    CrustDocument* raw() noexcept { return ptr_.get(); }
    const CrustDocument* raw() const noexcept { return ptr_.get(); }

private:
    explicit Document(CrustDocument* raw) : ptr_(raw, &::crust_doc_free) {}
    std::unique_ptr<CrustDocument, decltype(&::crust_doc_free)> ptr_;
};

} // namespace crust
