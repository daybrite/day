// Copyright © The Daybrite Project
// SPDX-License-Identifier: MPL-2.0
// Included inside shim.cpp's C ABI block. Every drawing goes through paint_canvas,
// whether its destination is a live control or an offscreen PNG.
extern "C++" {
namespace WC = winrt::Microsoft::Graphics::Canvas;
namespace WCG = WC::Geometry;
namespace WCB = WC::Brushes;
namespace WCE = WC::Effects;
namespace WCT = WC::Text;
namespace WCX = WC::UI::Xaml;
namespace WFN = winrt::Windows::Foundation::Numerics;

// Cargo does not run MSBuild's WinRT registration task. Preload Win2D from the
// app-local DLL, with the pinned SDK cache as the development fallback. C++/WinRT's
// normal activation then finds it by namespace. Do not replace winrt_activation_handler:
// delegating only to RoGetActivationFactory bypasses C++/WinRT's DLL fallback and
// breaks other unpackaged components such as WebView2 after the first canvas draws.
static void canvas_activate() {
    static HMODULE module = [] {
        wchar_t path[32768]{};
        GetModuleFileNameW(nullptr, path, 32768);
        std::wstring local(path);
        local.resize(local.find_last_of(L"\\/") + 1);
        local += L"Microsoft.Graphics.Canvas.dll";
        auto dll = LoadLibraryExW(local.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        if (!dll) dll = LoadLibraryExW(DAY_WIN2D_DLL, nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
        return dll;
    }();
    if (!module) winrt::throw_hresult(HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND));
}

static WC::CanvasDevice canvas_device() {
    canvas_activate();
    return WC::CanvasDevice::GetSharedDevice();
}

static winrt::com_ptr<IWICImagingFactory> canvas_wic() {
    return winrt::create_instance<IWICImagingFactory>(CLSID_WICImagingFactory);
}

struct CanvasPixels { uint32_t width, height; std::vector<uint8_t> bytes; };
static CanvasPixels canvas_decode(std::vector<uint8_t> const& bytes, uint32_t fit_w = 0, uint32_t fit_h = 0) {
    auto factory = canvas_wic();
    winrt::com_ptr<IWICStream> stream;
    winrt::check_hresult(factory->CreateStream(stream.put()));
    winrt::check_hresult(stream->InitializeFromMemory(const_cast<BYTE*>(bytes.data()), static_cast<DWORD>(bytes.size())));
    winrt::com_ptr<IWICBitmapDecoder> decoder;
    winrt::check_hresult(factory->CreateDecoderFromStream(stream.get(), nullptr, WICDecodeMetadataCacheOnLoad, decoder.put()));
    winrt::com_ptr<IWICBitmapFrameDecode> frame;
    winrt::check_hresult(decoder->GetFrame(0, frame.put()));
    uint32_t w, h;
    winrt::check_hresult(frame->GetSize(&w, &h));
    // The same allocation limit as Day's export API, also for imported image buffers.
    if (!w || !h || w > 16384 || h > 16384 || uint64_t(w) * h > 64000000) winrt::throw_hresult(E_INVALIDARG);
    winrt::com_ptr<IWICBitmapSource> source = frame.as<IWICBitmapSource>();
    if (fit_w && fit_h) {
        double scale = (std::min)({1.0, double(fit_w) / w, double(fit_h) / h});
        uint32_t nw = (std::max)(1u, uint32_t(std::round(w * scale)));
        uint32_t nh = (std::max)(1u, uint32_t(std::round(h * scale)));
        if (nw != w || nh != h) {
            winrt::com_ptr<IWICBitmapScaler> scaler;
            winrt::check_hresult(factory->CreateBitmapScaler(scaler.put()));
            winrt::check_hresult(scaler->Initialize(source.get(), nw, nh, WICBitmapInterpolationModeFant));
            source = scaler.as<IWICBitmapSource>(); w = nw; h = nh;
        }
    }
    winrt::com_ptr<IWICFormatConverter> converter;
    winrt::check_hresult(factory->CreateFormatConverter(converter.put()));
    winrt::check_hresult(converter->Initialize(source.get(), GUID_WICPixelFormat32bppPBGRA,
        WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom));
    CanvasPixels pixels{w, h, std::vector<uint8_t>(size_t(w) * h * 4)};
    winrt::check_hresult(converter->CopyPixels(nullptr, w * 4, static_cast<UINT>(pixels.bytes.size()), pixels.bytes.data()));
    return pixels;
}

static std::vector<uint8_t> canvas_png(CanvasPixels const& pixels) {
    auto factory = canvas_wic();
    winrt::com_ptr<IStream> stream;
    winrt::check_hresult(CreateStreamOnHGlobal(nullptr, TRUE, stream.put()));
    winrt::com_ptr<IWICBitmapEncoder> encoder;
    winrt::check_hresult(factory->CreateEncoder(GUID_ContainerFormatPng, nullptr, encoder.put()));
    winrt::check_hresult(encoder->Initialize(stream.get(), WICBitmapEncoderNoCache));
    winrt::com_ptr<IWICBitmapFrameEncode> frame;
    winrt::check_hresult(encoder->CreateNewFrame(frame.put(), nullptr));
    winrt::check_hresult(frame->Initialize(nullptr));
    winrt::check_hresult(frame->SetSize(pixels.width, pixels.height));
    WICPixelFormatGUID format = GUID_WICPixelFormat32bppBGRA;
    winrt::check_hresult(frame->SetPixelFormat(&format));
    // PNG stores straight alpha. Let WIC perform the premultiplied conversion.
    winrt::com_ptr<IWICBitmap> bitmap;
    winrt::check_hresult(factory->CreateBitmapFromMemory(pixels.width, pixels.height,
        GUID_WICPixelFormat32bppPBGRA, pixels.width * 4, static_cast<UINT>(pixels.bytes.size()),
        const_cast<BYTE*>(pixels.bytes.data()), bitmap.put()));
    winrt::com_ptr<IWICFormatConverter> converter;
    winrt::check_hresult(factory->CreateFormatConverter(converter.put()));
    winrt::check_hresult(converter->Initialize(bitmap.get(), format, WICBitmapDitherTypeNone,
        nullptr, 0, WICBitmapPaletteTypeCustom));
    winrt::check_hresult(frame->WriteSource(converter.get(), nullptr));
    winrt::check_hresult(frame->Commit());
    winrt::check_hresult(encoder->Commit());
    STATSTG stat{};
    winrt::check_hresult(stream->Stat(&stat, STATFLAG_NONAME));
    std::vector<uint8_t> bytes(static_cast<size_t>(stat.cbSize.QuadPart));
    winrt::check_hresult(stream->Seek({}, STREAM_SEEK_SET, nullptr));
    ULONG read = 0;
    winrt::check_hresult(stream->Read(bytes.data(), static_cast<ULONG>(bytes.size()), &read));
    if (read != bytes.size()) winrt::throw_hresult(E_FAIL);
    return bytes;
}

static std::map<uint64_t, WC::CanvasBitmap> canvas_images;
static WC::CanvasBitmap canvas_image(WC::CanvasDevice const& device, uint64_t id) {
    auto encoded = xaml_bitmaps().find(id);
    if (encoded == xaml_bitmaps().end()) return nullptr;
    auto found = canvas_images.find(id);
    if (found != canvas_images.end() && found->second.Device() == device) return found->second;
    auto pixels = canvas_decode(encoded->second);
    auto bitmap = WC::CanvasBitmap::CreateFromBytes(device, pixels.bytes, pixels.width, pixels.height,
        winrt::Windows::Graphics::DirectX::DirectXPixelFormat::B8G8R8A8UIntNormalized, 96,
        WC::CanvasAlphaMode::Premultiplied);
    canvas_images.insert_or_assign(id, bitmap);
    return bitmap;
}

static WCT::CanvasTextLayout canvas_text(WC::CanvasDevice const& device, std::string const& text,
                                        float size, int weight, bool italic, std::string const& family) {
    WCT::CanvasTextFormat format;
    format.FontSize(size);
    format.FontFamily(hs(family.empty() ? "Segoe UI" : family.c_str()));
    format.FontWeight(winrt::Windows::UI::Text::FontWeight{static_cast<uint16_t>(weight ? weight : 400)});
    format.FontStyle(italic ? winrt::Windows::UI::Text::FontStyle::Italic : winrt::Windows::UI::Text::FontStyle::Normal);
    format.WordWrapping(WCT::CanvasWordWrapping::NoWrap);
    return WCT::CanvasTextLayout(device, hs(text.c_str()), format, 0, 0);
}

// ---- what a drawing keeps between paints ----

/// Native objects by content, forgetting the ones no drawing asks for any more: two generations
/// of a bounded weight each. A hit moves its entry to the young one; when that is full it becomes
/// the old one, and what was still in the old one goes. An animation whose shapes all change
/// therefore costs a bounded amount of memory, and a drawing larger than the bound loses its
/// oldest entries instead of all of them.
template <class K, class V> struct CanvasCache {
    struct Slot { V value; size_t weight; };
    std::unordered_map<K, Slot> young, old;
    size_t limit, held = 0;
    explicit CanvasCache(size_t most) : limit(most) {}
    void put(K const& key, V value, size_t weight) {
        if (held + weight > limit && !young.empty()) { old = std::move(young); young = {}; held = 0; }
        held += weight;
        young.insert_or_assign(key, Slot{std::move(value), weight});
    }
    /// The value, or a null one.
    V get(K const& key) {
        if (auto hit = young.find(key); hit != young.end()) return hit->second.value;
        auto hit = old.find(key);
        if (hit == old.end()) return V{nullptr};
        Slot slot = std::move(hit->second);
        old.erase(hit);
        V value = slot.value;
        put(key, std::move(slot.value), slot.weight);
        return value;
    }
    void clear() { young.clear(); old.clear(); held = 0; }
};

/// One laid-out line of text, with the box its anchor is measured from.
struct CanvasLine { WCT::CanvasTextLayout layout{nullptr}; float width = 0, height = 0, baseline = 0; };

/// The caches every canvas shares, emptied when the device they were built on is replaced.
struct CanvasShared {
    WC::CanvasDevice device{nullptr};
    // Weighed in coordinates: a chart's one long line counts for as much as many small shapes.
    CanvasCache<uint64_t, WCG::CanvasGeometry> figures{1 << 19};
    CanvasCache<std::string, WCB::ICanvasBrush> gradients{1 << 10};
    CanvasCache<std::string, std::shared_ptr<CanvasLine>> lines{1 << 12};
};
static CanvasShared& canvas_shared(WC::CanvasDevice const& device) {
    static CanvasShared shared;
    if (shared.device != device) {
        shared.figures.clear(); shared.gradients.clear(); shared.lines.clear();
        shared.device = device;
    }
    return shared;
}

// ---- the display list, decoded once when it arrives ----

enum class CanvasOp : uint8_t { Fill, Stroke, Text, Image, Tile, Save, Restore, Concat, Clip, Shadow, Blend, Layer };
enum class CanvasShape : uint8_t { Rect, RoundRect, Ellipse, Line, Arc, Figure };

/// One operation. `v` holds its numbers: a rectangle as x, y, width, height (never negative),
/// then the corner radius or the arc's start and sweep; a line's two ends; a transform; an
/// image's or a tile's rectangle, then the opacity or the tile's size. The indices name what the
/// record refers to in its list, -1 for nothing.
struct CanvasRecord {
    CanvasOp op{}; CanvasShape shape = CanvasShape::Rect;
    int mode = 0;                                      // the blend mode; a text's anchor
    float v[6]{};
    float width = 0;                                   // of a stroke; the size of a text
    WUI::Color color{};
    int item = -1;                                     // a figure, text run, image region or layer
    int gradient = -1, pen = -1, stamp = -1;
    bool dashed = false;
    uint64_t bitmap = 0;
};
/// A path or polygon, as its place in the geometry channel, and the native geometry once drawn.
struct CanvasFigure {
    size_t at = 0, count = 0; bool polygon = false; int rule = 0; uint64_t key = 0;
    WF::Rect box{};                                    // what a gradient's unit points measure
    WCG::CanvasGeometry geometry{nullptr};
};
struct CanvasGradient {
    int kind = 0; float v[4]{}; std::vector<WCB::CanvasGradientStop> stops; std::string key;
    WCB::ICanvasBrush brush{nullptr};
};
struct CanvasRun { std::string text, family; int weight = 0; bool italic = false; std::shared_ptr<CanvasLine> line; };
struct CanvasCopies { size_t first = 0, count = 0; };
struct CanvasLayerStyle {
    float opacity = 1, blur = 0; bool mask = false, recolors = false, adds_alpha = false;
    // Something drawn straight into the layer blends with what the layer holds already.
    bool reads_back = false;
    WCE::Matrix5x4 matrix{};
};

/// Whether a mode needs the picture behind it as an input, which no Direct2D target gives while
/// it is drawn to. Add and Erase are done by the target itself.
static bool canvas_reads_back(int mode) { return mode >= 1 && mode <= 13 && mode != 6 && mode != 7; }

/// Every number in a list separated by spaces.
static void canvas_numbers(std::string_view text, std::vector<float>& out) {
    const char* at = text.data(); const char* end = at + text.size();
    while (at < end) {
        if (*at == ' ') { ++at; continue; }
        float value = 0;
        auto parsed = std::from_chars(at, end, value);
        if (parsed.ec != std::errc()) break;
        out.push_back(value); at = parsed.ptr;
    }
}

struct CanvasDisplayList {
    std::vector<CanvasRecord> records;
    std::vector<double> points;                        // the geometry channel
    std::vector<CanvasFigure> figures;
    std::vector<CanvasGradient> gradients;
    std::vector<WCG::CanvasStrokeStyle> pens;
    std::vector<CanvasRun> runs;
    std::vector<WF::Rect> regions;
    std::vector<CanvasCopies> stamps;
    std::vector<WFN::float2> places;
    std::vector<CanvasLayerStyle> layers;
    bool reads_back = false;                           // as `CanvasLayerStyle::reads_back`, for the canvas
    WC::CanvasDevice device{nullptr};

    /// The channels of `day_spec::encode_ops_with_geometry`.
    void assign(const double* nums, int count, const char* joined, const double* geometry, int geometry_count);
    /// Ready for painting on `on`: native objects made for a device that was lost are dropped.
    void prepare(WC::CanvasDevice const& on) {
        if (device == on) return;
        for (auto& figure : figures) figure.geometry = nullptr;
        for (auto& gradient : gradients) gradient.brush = nullptr;
        for (auto& run : runs) run.line = nullptr;
        device = on;
    }
};

void CanvasDisplayList::assign(const double* nums, int count, const char* joined, const double* geometry, int geometry_count) {
    records.clear(); figures.clear(); gradients.clear(); pens.clear(); runs.clear(); regions.clear();
    stamps.clear(); places.clear(); layers.clear(); reads_back = false;
    points.assign(geometry, geometry + geometry_count);
    records.reserve(size_t(count) / 9);
    // The texts are positional: every record that has one takes the next.
    std::string_view rest = joined ? joined : "";
    auto text = [&rest] {
        const size_t end = rest.find('\x1f');
        auto entry = rest.substr(0, end);
        rest = end == std::string_view::npos ? std::string_view{} : rest.substr(end + 1);
        return entry;
    };
    // What the prefix records have said about the next drawing record.
    struct Pen { bool set = false; int cap = 0, join = 0; float miter = 10, phase = 0; std::vector<float> dash; } pen;
    int gradient = -1, stamp = -1, region = -1, weight = 0; bool italic = false; std::string family;
    // The last pen made, for the runs of equal strokes a drawing is full of.
    Pen made; float made_width = 0;
    // Which layer each open save belongs to, and the layers around the current record.
    std::vector<bool> opens_layer; std::vector<int> around;
    auto figure = [&](double const* p, bool polygon, int rule) {
        const double first = p[2], amount = p[3];
        CanvasFigure f; f.polygon = polygon; f.rule = rule;
        std::memcpy(&f.key, p + 1, sizeof f.key);
        if (first >= 0 && amount > 0 && first + amount <= double(points.size())) { f.at = size_t(first); f.count = size_t(amount); }
        double x0 = 0, y0 = 0, x1 = 0, y1 = 0; bool any = false;
        for (size_t i = f.at, end = f.at + f.count; i < end;) {
            const int code = polygon ? 1 : int(points[i++]);
            for (int pair = code == 4 ? 0 : code == 3 ? 3 : code == 2 ? 2 : 1; pair > 0 && i + 1 < end; --pair, i += 2) {
                const double x = points[i], y = points[i + 1];
                if (!any) { x0 = x1 = x; y0 = y1 = y; any = true; }
                x0 = (std::min)(x0, x); x1 = (std::max)(x1, x); y0 = (std::min)(y0, y); y1 = (std::max)(y1, y);
            }
            if (polygon && i + 1 >= end) break;
        }
        f.box = {float(x0), float(y0), float(x1 - x0), float(y1 - y0)};
        figures.push_back(std::move(f));
        return int(figures.size()) - 1;
    };
    // A rectangle measured from its far corner is the same rectangle.
    auto rectangle = [](CanvasRecord& r, double const* p) {
        const double w = p[3], h = p[4];
        r.v[0] = float(w < 0 ? p[1] + w : p[1]); r.v[1] = float(h < 0 ? p[2] + h : p[2]);
        r.v[2] = float(std::abs(w)); r.v[3] = float(std::abs(h));
    };
    for (int i = 0; i + 8 < count; i += 9) {
        const double* p = nums + i;
        const int kind = int(p[0]);
        CanvasRecord r;
        switch (kind) {
        case 14: {
            CanvasGradient g; g.kind = int(p[6]);
            for (int k = 0; k < 4; ++k) g.v[k] = float(p[1 + k]);
            auto stops = text();
            const char* at = stops.data(); const char* end = at + stops.size();
            while (at < end) {
                if (*at == ' ') { ++at; continue; }
                float offset = 0; unsigned bits = 0;
                auto x = std::from_chars(at, end, offset); if (x.ec != std::errc() || x.ptr == end) break;
                auto y = std::from_chars(x.ptr + 1, end, bits, 16); if (y.ec != std::errc()) break;
                g.stops.push_back({offset, color_argb(bits)}); at = y.ptr;
            }
            std::stable_sort(g.stops.begin(), g.stops.end(), [](auto const& x, auto const& y) { return x.Position < y.Position; });
            gradient = -1;
            if (g.stops.size() >= 2) {
                g.key = char('0' + g.kind); g.key += stops;
                gradient = int(gradients.size()); gradients.push_back(std::move(g));
            }
            continue;
        }
        case 18:
            pen = {true, int(p[1]), int(p[2]), float(p[3]), float(p[4]), {}};
            canvas_numbers(text(), pen.dash);
            // A pattern of odd length runs twice, dashes and gaps trading places, before it repeats.
            if (pen.dash.size() % 2) { auto once = pen.dash; pen.dash.insert(pen.dash.end(), once.begin(), once.end()); }
            continue;
        case 19: weight = int(p[1]); italic = p[2] != 0; family = text(); continue;
        case 20: stamp = int(stamps.size()); stamps.push_back({places.size(), size_t((std::max)(p[1], 0.0))}); continue;
        case 21:
            if (stamp >= 0)
                for (int k = 0; k < 4 && places.size() < stamps[stamp].first + stamps[stamp].count; ++k)
                    places.push_back({float(p[1 + k * 2]), float(p[2 + k * 2])});
            continue;
        case 23: region = int(regions.size()); regions.push_back({float(p[1]), float(p[2]), float(p[3]), float(p[4])}); continue;
        case 8: r.op = CanvasOp::Save; opens_layer.push_back(false); records.push_back(r); continue;
        case 9:
            if (opens_layer.empty()) continue;
            if (opens_layer.back()) around.pop_back();
            opens_layer.pop_back();
            r.op = CanvasOp::Restore; records.push_back(r); continue;
        case 26: {
            CanvasLayerStyle style;
            style.opacity = std::clamp(float(p[1]), 0.0f, 1.0f); style.blur = (std::max)(float(p[2]), 0.0f); style.mask = p[3] != 0;
            std::vector<float> m; canvas_numbers(text(), m);
            if (p[4] != 0 && m.size() == 20) {
                // Day writes a row per output channel, Direct2D one per input.
                float turned[20]; static_assert(sizeof turned == sizeof style.matrix);
                for (int in = 0; in < 5; ++in) for (int out = 0; out < 4; ++out) turned[in * 4 + out] = m[out * 5 + in];
                std::memcpy(&style.matrix, turned, sizeof turned);
                style.recolors = true; style.adds_alpha = m[19] > 0;
            }
            r.op = CanvasOp::Layer; r.item = int(layers.size());
            opens_layer.push_back(true); around.push_back(r.item);
            layers.push_back(style); records.push_back(r); continue;
        }
        case 10: r.op = CanvasOp::Concat; for (int k = 0; k < 6; ++k) r.v[k] = float(p[1 + k]); records.push_back(r); continue;
        // Graphics state, like the clip: a transparent color is no shadow, and a mode this
        // decoder does not know draws as Normal.
        case 24:
            r.op = CanvasOp::Shadow; r.color = color_argb(static_cast<unsigned>(p[8]));
            r.v[0] = float(p[1]); r.v[1] = float(p[2]); r.v[2] = (std::max)(float(p[3]), 0.0f); records.push_back(r); continue;
        case 25:
            r.op = CanvasOp::Blend; r.mode = int(p[1]); if (r.mode < 0 || r.mode > 13) r.mode = 0;
            if (canvas_reads_back(r.mode)) (around.empty() ? reads_back : layers[around.back()].reads_back) = true;
            records.push_back(r); continue;
        default: break;
        }
        bool draws = true;
        r.color = color_argb(static_cast<unsigned>(p[8]));
        r.gradient = gradient; r.stamp = stamp;
        const int shape = kind == 17 ? (int(p[6]) == 1 ? 2 : int(p[6]) == 2 ? 3 : int(p[6]) == 3 ? 15 : int(p[6]) == 4 ? 11 : 0) : kind;
        switch (shape) {
        case 0: case 1: rectangle(r, p); r.op = shape == 1 ? CanvasOp::Stroke : CanvasOp::Fill; break;
        case 2: case 13: r.shape = CanvasShape::RoundRect; rectangle(r, p);
            // Direct2D limits a corner's two radii separately, which makes an ellipse of a radius
            // past half the short side; everywhere else that is a capsule.
            r.v[4] = std::clamp(float(p[5]), 0.0f, (std::min)(r.v[2], r.v[3]) / 2);
            r.op = shape == 13 ? CanvasOp::Stroke : CanvasOp::Fill; break;
        case 3: case 4: r.shape = CanvasShape::Ellipse; rectangle(r, p); r.op = shape == 4 ? CanvasOp::Stroke : CanvasOp::Fill; break;
        case 5: r.shape = CanvasShape::Arc; rectangle(r, p); r.v[4] = float(p[5]); r.v[5] = float(p[6]); r.op = CanvasOp::Stroke;
            // Its geometry is kept where a path's is.
            r.item = int(figures.size()); figures.emplace_back(); break;
        case 6: r.shape = CanvasShape::Line; for (int k = 0; k < 4; ++k) r.v[k] = float(p[1 + k]); r.op = CanvasOp::Stroke; break;
        case 11: case 12: case 15: case 16:
            text(); // Its points came as numbers; the entry is empty and still takes a place.
            r.shape = CanvasShape::Figure; r.item = figure(p, shape < 15, int(kind == 17 ? p[5] : p[6]));
            r.op = shape == 12 || shape == 16 ? CanvasOp::Stroke : CanvasOp::Fill; break;
        case 7:
            r.op = CanvasOp::Text; r.v[0] = float(p[1]); r.v[1] = float(p[2]); r.width = float(p[5]); r.mode = int(p[6]);
            r.item = int(runs.size()); runs.push_back({std::string(text()), family, weight, italic, nullptr});
            draws = r.width > 0 && std::isfinite(r.width); break;
        case 22: case 27:
            r.op = shape == 22 ? CanvasOp::Image : CanvasOp::Tile; for (int k = 0; k < 4; ++k) r.v[k] = float(p[1 + k]);
            r.bitmap = static_cast<uint64_t>(p[5]); r.v[4] = float(p[6]); r.v[5] = float(p[7]); r.item = region;
            draws = r.v[2] > 0 && r.v[3] > 0 && (shape == 22 || (r.v[4] > 0 && r.v[5] > 0)); break;
        default: draws = false; break;
        }
        if (kind == 17) r.op = CanvasOp::Clip;
        if (r.op == CanvasOp::Stroke) {
            r.width = float(p[7]); draws = draws && r.width > 0;
            if (draws && pen.set) {
                const bool again = made.set && made.cap == pen.cap && made.join == pen.join && made.miter == pen.miter
                    && made.phase == pen.phase && made.dash == pen.dash && (pen.dash.empty() || made_width == r.width);
                if (!again) {
                    WCG::CanvasStrokeStyle style;
                    auto cap = pen.cap == 1 ? WCG::CanvasCapStyle::Round : pen.cap == 2 ? WCG::CanvasCapStyle::Square : WCG::CanvasCapStyle::Flat;
                    style.StartCap(cap); style.EndCap(cap); style.DashCap(cap);
                    // Past its limit a miter is cut to a bevel, not to the limit's length.
                    style.LineJoin(pen.join == 1 ? WCG::CanvasLineJoin::Round : pen.join == 2 ? WCG::CanvasLineJoin::Bevel
                                                                                             : WCG::CanvasLineJoin::MiterOrBevel);
                    style.MiterLimit(pen.miter);
                    if (!pen.dash.empty()) {
                        // Day dashes are lengths; Direct2D's are multiples of the stroke's width.
                        auto dash = pen.dash; for (auto& length : dash) length /= r.width;
                        style.CustomDashStyle(dash); style.DashOffset(pen.phase / r.width);
                    }
                    pens.push_back(style); made = pen; made_width = r.width;
                }
                r.pen = int(pens.size()) - 1; r.dashed = !pen.dash.empty();
            }
        }
        if (draws) records.push_back(r);
        gradient = stamp = region = -1; pen.set = false; weight = 0; italic = false; family.clear();
    }
}

/// A path's or polygon's geometry from its place in the geometry channel.
static WCG::CanvasGeometry canvas_figure(WC::CanvasDevice const& device, CanvasFigure const& figure, const double* p) {
    WCG::CanvasPathBuilder path(device);
    path.SetFilledRegionDetermination(figure.rule == 1 ? WCG::CanvasFilledRegionDetermination::Alternate
                                                       : WCG::CanvasFilledRegionDetermination::Winding);
    const double* end = p + figure.count;
    auto next = [&p] { WFN::float2 at{float(p[0]), float(p[1])}; p += 2; return at; };
    if (figure.polygon) {
        if (figure.count >= 2) {
            path.BeginFigure(next());
            while (end - p >= 2) path.AddLine(next());
            path.EndFigure(WCG::CanvasFigureLoop::Closed);
        }
        return WCG::CanvasGeometry::CreatePath(path);
    }
    bool open = false; WFN::float2 start{};
    while (p < end) {
        const int code = int(*p++);
        if (code == 4) {
            if (open) path.EndFigure(WCG::CanvasFigureLoop::Closed);
            open = false; continue;
        }
        if (end - p < (code == 3 ? 6 : code == 2 ? 4 : 2)) break;
        if (code == 0) {
            if (open) path.EndFigure(WCG::CanvasFigureLoop::Open);
            start = next(); path.BeginFigure(start); open = true; continue;
        }
        // What follows a closed contour goes on from where that contour started.
        if (!open) { path.BeginFigure(start); open = true; }
        if (code == 1) path.AddLine(next());
        else if (code == 2) { auto a = next(); path.AddQuadraticBezier(a, next()); }
        else { auto a = next(); auto b = next(); path.AddCubicBezier(a, b, next()); }
    }
    if (open) path.EndFigure(WCG::CanvasFigureLoop::Open);
    return WCG::CanvasGeometry::CreatePath(path);
}

// ---- conic gradients (docs/canvas.md "Conic gradients") ----
//
// Direct2D has no conic brush, so one is drawn as a fan of thin wedges around the center, each
// a flat color, clipped to the shape (or to the stroke's outline). The wedge edges fall on a
// uniform grid plus every stop offset, so a hard stop lands exactly where it was put.

/// The color `turn` (0..=1 of a full turn from the start angle) names: linear between stops,
/// channel by channel, flat before the first and after the last. `ConicGradient::color_at`.
static WUI::Color conic_color(std::vector<WCB::CanvasGradientStop> const& stops, double turn) {
    if (stops.empty()) return WUI::Color{};
    if (turn <= stops.front().Position) return stops.front().Color;
    for (size_t i = 1; i < stops.size(); ++i) {
        auto const& a = stops[i - 1];
        auto const& b = stops[i];
        if (turn <= b.Position) {
            double k = b.Position > a.Position ? (turn - a.Position) / (b.Position - a.Position) : 1.0;
            auto mix = [k](uint8_t x, uint8_t y) {
                return static_cast<uint8_t>(std::lround(x + (double(y) - double(x)) * k));
            };
            return WUI::Color{mix(a.Color.A, b.Color.A), mix(a.Color.R, b.Color.R),
                              mix(a.Color.G, b.Color.G), mix(a.Color.B, b.Color.B)};
        }
    }
    return stops.back().Color;
}

/// The wedge edges, as ascending turns from 0 to 1: `steps` equal parts and every stop offset.
static std::vector<double> conic_turns(std::vector<WCB::CanvasGradientStop> const& stops, int steps) {
    std::vector<double> at;
    at.reserve(size_t(steps) + stops.size() + 1);
    for (int i = 0; i <= steps; ++i) at.push_back(double(i) / steps);
    for (auto const& stop : stops)
        if (stop.Position > 0 && stop.Position < 1) at.push_back(double(stop.Position));
    std::sort(at.begin(), at.end());
    at.erase(std::unique(at.begin(), at.end()), at.end());
    return at;
}

/// How many equal wedges a fan reaching `reach` units from its center is cut into: one per two
/// units of circumference, never coarser than one degree nor finer than a quarter of one.
static int conic_steps(double reach) {
    double wanted = std::ceil(reach * 3.14159265358979323846);
    return int(std::clamp(wanted, 360.0, 1440.0));
}

/// Fill `region` with the conic gradient whose center is the unit point (`ux`, `uy`) of
/// `box` and whose first stop sits at `start_deg` (clockwise from +x, y down).
///
/// The wedges are drawn aliased with the Copy blend inside one layer clipped to `region`:
/// each overlaps the next by a sliver the next one then overwrites, so neighbors neither
/// leave a gap nor double a translucent color, and the layer's antialiased mask is the only
/// soft edge. The layer starts filled with the color the turn ends on, which is what shows in
/// the one place two wedges only touch (where the turn closes).
static void canvas_conic(WC::CanvasDrawingSession const& s, WCG::CanvasGeometry const& region,
                         WF::Rect const& box, float ux, float uy, float start_deg,
                         std::vector<WCB::CanvasGradientStop> const& stops) {
    auto cover = region.ComputeBounds();
    if (!(cover.Width > 0) || !(cover.Height > 0)) return;
    const double cx = box.X + ux * box.Width, cy = box.Y + uy * box.Height;
    double reach = 0;
    for (double x : {double(cover.X), double(cover.X) + cover.Width})
        for (double y : {double(cover.Y), double(cover.Y) + cover.Height})
            reach = (std::max)(reach, std::hypot(x - cx, y - cy));
    const int steps = conic_steps(reach);
    const auto turns = conic_turns(stops, steps);
    constexpr double tau = 6.28318530717958647692;
    const double start = double(start_deg) / 360.0, pad = 0.25 / steps;
    // A triangle's far side is a chord: push its corners out so the chord clears `reach`.
    const double radius = (reach + 1) * 1.01 / std::cos(tau * (1.0 / steps + pad) / 2);
    auto device = s.Device();
    auto layer = s.CreateLayer(1.0f, region);
    const auto antialiasing = s.Antialiasing();
    const auto blend = s.Blend();
    s.Antialiasing(WC::CanvasAntialiasing::Aliased);
    s.Blend(WC::CanvasBlend::Copy);
    try {
        s.FillRectangle(cover, conic_color(stops, 1.0));
        for (size_t i = 0; i + 1 < turns.size(); ++i) {
            const double from = turns[i], to = turns[i + 1];
            const double a0 = tau * (start + from);
            const double a1 = tau * (start + (i + 2 < turns.size() ? to + pad : to));
            const WFN::float2 corners[3] = {
                {float(cx), float(cy)},
                {float(cx + radius * std::cos(a0)), float(cy + radius * std::sin(a0))},
                {float(cx + radius * std::cos(a1)), float(cy + radius * std::sin(a1))},
            };
            s.FillGeometry(WCG::CanvasGeometry::CreatePolygon(device, corners),
                           conic_color(stops, (from + to) / 2));
        }
    } catch (...) {
        s.Antialiasing(antialiasing); s.Blend(blend); layer.Close();
        throw;
    }
    s.Antialiasing(antialiasing);
    s.Blend(blend);
    layer.Close();
}

/// Offscreen targets kept between a canvas's paints, so an animated one that blends does not
/// allocate them again each time. One is free again only when the paint that took it has ended:
/// until then a session may still have to draw from it.
struct CanvasScratch {
    struct Target { WC::CanvasRenderTarget bitmap; bool taken; };
    std::vector<Target> targets;
    WC::CanvasRenderTarget take(WC::CanvasDevice const& device, float width, float height, float dpi) {
        for (auto& t : targets) {
            if (t.taken || t.bitmap.Device() != device || t.bitmap.Dpi() != dpi) continue;
            const auto size = t.bitmap.Size();
            if (size.Width == width && size.Height == height) { t.taken = true; return t.bitmap; }
        }
        targets.push_back({WC::CanvasRenderTarget(device, width, height, dpi), true});
        return targets.back().bitmap;
    }
    /// End a paint: what it had no use for goes.
    void settle() {
        targets.erase(std::remove_if(targets.begin(), targets.end(), [](Target const& t) { return !t.taken; }), targets.end());
        for (auto& t : targets) t.taken = false;
    }
};

/// The box around `r` under `m`.
static WF::Rect canvas_through(WF::Rect const& r, WFN::float3x2 const& m) {
    float x0 = 0, y0 = 0, x1 = 0, y1 = 0; bool any = false;
    for (float x : {r.X, r.X + r.Width}) for (float y : {r.Y, r.Y + r.Height}) {
        const auto p = WFN::transform(WFN::float2{x, y}, m);
        if (!any) { x0 = x1 = p.x; y0 = y1 = p.y; any = true; }
        x0 = (std::min)(x0, p.x); x1 = (std::max)(x1, p.x); y0 = (std::min)(y0, p.y); y1 = (std::max)(y1, p.y);
    }
    return {x0, y0, x1 - x0, y1 - y0};
}

/// One paint of a display list. Positions are canvas coordinates: the destination's units, with
/// `scale` of them to a point (1 on screen, the pixel scale for an export).
///
/// What Direct2D does not have lives here:
///
/// - A shadow is a `ShadowEffect` over a command list holding the one record, drawn under it with
///   no transform, so its offset and blur are points whatever the current transform is.
///   `BlurAmount` is the Gaussian's standard deviation: half Day's blur.
/// - A layer is recorded into a command list of its own, and its Restore draws that list through
///   the layer's effects under the state its record was met in. A command list has no size, so
///   Direct2D renders the part the clip leaves, and nothing is lost where a blur reaches past it.
/// - Add is Direct2D's own primitive blend and Erase its DestinationOut composite, both applied to
///   the record as an image. The clip is then cut into that image, because a clip layer on the
///   target would confine either one to the layer's own, empty, content. A mask is the Erase of
///   everything the mask leaves empty.
/// - The separable modes need the picture behind them as an input (`BlendEffect`), and a target
///   cannot be read while it is drawn to. The canvas or layer that uses one is painted into an
///   offscreen target instead, and the part a record is about to change is copied aside first.
///   The backdrop is therefore only ever this canvas, or this layer.
struct CanvasPainter {
    struct Shade { WUI::Color color{}; float dx = 0, dy = 0, blur = 0; bool on = false; };
    struct State { WFN::float3x2 transform; Shade shade; int blend = 0; };
    struct Clip { WF::Rect rect{}; WCG::CanvasGeometry geometry{nullptr}; WFN::float3x2 transform; };
    struct Saved { State state; size_t clips; int layer; };
    /// What is being drawn to: the destination, a layer's command list, or an offscreen target.
    struct Surface {
        WC::CanvasDrawingSession session{nullptr};
        bool owned = false;
        WC::CanvasCommandList list{nullptr};
        WC::CanvasRenderTarget front{nullptr}, back{nullptr};
        WF::Rect area{};                               // what of the canvas it matters for
        WFN::float2 shift{};                           // from canvas coordinates to the session's
        // The clip stack, and the layers that realize it. They are opened when something is
        // drawn and closed whenever a record must reach the target unclipped (see above).
        std::vector<Clip> clips;
        std::vector<WC::CanvasActiveLayer> open;
        WFN::float3x2 placed{}; bool is_placed = false;
        void place(WFN::float3x2 m) {
            m.m31 += shift.x; m.m32 += shift.y;
            if (is_placed && m == placed) return;
            session.Transform(m); placed = m; is_placed = true;
        }
        void plain() { place(WFN::make_float3x2_translation(-shift)); }
        void clip() {
            while (open.size() < clips.size()) {
                auto const& c = clips[open.size()];
                place(c.transform);
                open.push_back(c.geometry ? session.CreateLayer(1.0f, c.geometry) : session.CreateLayer(1.0f, c.rect));
            }
        }
        void unclip(size_t keep) { while (open.size() > keep) { open.back().Close(); open.pop_back(); } }
    };

    WC::CanvasDevice device; CanvasDisplayList& list; CanvasScratch& scratch; float scale, dpi;
    WCB::CanvasSolidColorBrush ink; WCG::CanvasStrokeStyle plain_pen;
    State now; std::vector<Saved> saved; std::vector<Surface> surfaces;

    CanvasPainter(WC::CanvasDrawingSession const& ds, CanvasDisplayList& ops, CanvasScratch& kept, WF::Size size, float units)
        : device(ds.Device()), list(ops), scratch(kept), scale(units), dpi(ds.Dpi()), ink(device, color_argb(0)) {
        now.transform = WFN::make_float3x2_scale(scale);
        Surface root; root.session = ds; root.area = {0, 0, size.Width, size.Height};
        surfaces.push_back(std::move(root));
        if (list.reads_back && size.Width > 0 && size.Height > 0) {
            // The destination stays as it is until the end, when the whole picture goes over.
            Surface whole; whole.area = surfaces[0].area;
            if (offscreen(whole)) surfaces.push_back(std::move(whole));
        }
    }
    CanvasPainter(CanvasPainter const&) = delete;
    /// Close layers in reverse order, and the sessions made here, even if a drawing call failed.
    ~CanvasPainter() {
        while (!surfaces.empty()) {
            auto& s = surfaces.back();
            while (!s.open.empty()) { try { s.open.back().Close(); } catch (...) {} s.open.pop_back(); }
            if (s.owned) { try { s.session.Close(); } catch (...) {} }
            surfaces.pop_back();
        }
        scratch.settle();
    }

    /// Give `s` a target that can be read back. Not when it is larger than a texture may be: its
    /// modes then draw as Normal.
    bool offscreen(Surface& s) {
        try {
            s.front = scratch.take(device, s.area.Width, s.area.Height, dpi);
            s.back = scratch.take(device, s.area.Width, s.area.Height, dpi);
            s.session = s.front.CreateDrawingSession(); s.owned = true;
            s.session.Clear(color_argb(0));
            s.shift = {-s.area.X, -s.area.Y};
            return true;
        } catch (winrt::hresult_error const&) { s.front = nullptr; s.back = nullptr; return false; }
    }

    /// `r` out to whole pixels.
    WF::Rect snapped(WF::Rect const& r) const {
        const float k = dpi / 96;
        const float x0 = std::floor(r.X * k), y0 = std::floor(r.Y * k);
        return {x0 / k, y0 / k, (std::ceil((r.X + r.Width) * k) - x0) / k, (std::ceil((r.Y + r.Height) * k) - y0) / k};
    }
    static WF::Rect shared(WF::Rect const& a, WF::Rect const& b) {
        const float x0 = (std::max)(a.X, b.X), y0 = (std::max)(a.Y, b.Y);
        const float x1 = (std::min)(a.X + a.Width, b.X + b.Width), y1 = (std::min)(a.Y + a.Height, b.Y + b.Height);
        return {x0, y0, (std::max)(x1 - x0, 0.0f), (std::max)(y1 - y0, 0.0f)};
    }

    /// A command list of what `draw` does in canvas coordinates.
    template <class F> WC::CanvasCommandList record(F const& draw) {
        WC::CanvasCommandList made(device);
        auto s = made.CreateDrawingSession(); draw(s); s.Close();
        return made;
    }
    /// The shadow in force, cast by `image` where the image is.
    WC::ICanvasImage cast(WC::ICanvasImage const& image) const {
        WCE::ShadowEffect effect; effect.Source(image);
        effect.BlurAmount((std::min)(now.shade.blur / 2 * scale, 250.0f));
        effect.ShadowColor(now.shade.color);
        return effect;
    }

    /// Put `image`, moved by `at`, on the current surface in blend mode `mode`.
    void compose(WC::ICanvasImage const& image, WFN::float2 at, int mode) {
        auto& s = surfaces.back();
        if (mode == 0 || (canvas_reads_back(mode) && !s.front)) {
            s.clip(); s.place(WFN::float3x2::identity()); s.session.DrawImage(image, at);
            return;
        }
        // In the session's own coordinates from here on, the clip cut into the image.
        const WF::Rect whole{s.area.X + s.shift.x, s.area.Y + s.shift.y, s.area.Width, s.area.Height};
        WC::ICanvasImage cut = image;
        if (!s.clips.empty() || at.x != 0 || at.y != 0 || s.shift.x != 0 || s.shift.y != 0) {
            const auto shift = WFN::make_float3x2_translation(s.shift);
            cut = record([&](WC::CanvasDrawingSession const& to) {
                std::vector<WC::CanvasActiveLayer> open;
                for (auto const& c : s.clips) {
                    to.Transform(c.transform * shift);
                    open.push_back(c.geometry ? to.CreateLayer(1.0f, c.geometry) : to.CreateLayer(1.0f, c.rect));
                }
                to.Transform(WFN::make_float3x2_translation(at + s.shift)); to.DrawImage(image);
                while (!open.empty()) { open.back().Close(); open.pop_back(); }
            });
        }
        // An effect, so Direct2D composes it as one image, and bounded.
        auto one = [&cut](WF::Rect const& r) { WCE::CropEffect crop; crop.Source(cut); crop.SourceRectangle(r); return crop; };
        s.unclip(0); s.plain();
        constexpr auto nearest = WC::CanvasImageInterpolation::NearestNeighbor;
        if (mode == 6) {
            s.session.Blend(WC::CanvasBlend::Add); s.session.DrawImage(one(whole)); s.session.Blend(WC::CanvasBlend::SourceOver);
        } else if (mode == 7) {
            s.session.DrawImage(one(whole), whole.X, whole.Y, whole, 1.0f, nearest, WC::CanvasComposite::DestinationOut);
        } else {
            const auto r = shared(snapped(cut.GetBounds(s.session)), whole);
            if (!(r.Width > 0) || !(r.Height > 0)) return;
            const float k = dpi / 96;
            const int x = int(std::lround(r.X * k)), y = int(std::lround(r.Y * k));
            const int w = int(std::lround(r.Width * k)), h = int(std::lround(r.Height * k));
            s.session.Close(); s.owned = false;
            s.back.CopyPixelsFromBitmap(s.front, x, y, x, y, w, h);
            s.session = s.front.CreateDrawingSession(); s.owned = true; s.is_placed = false;
            using M = WCE::BlendEffectMode;
            constexpr M modes[] = {M::Multiply, M::Multiply, M::Screen, M::Overlay, M::Darken, M::Lighten, M::Multiply, M::Multiply,
                                   M::ColorDodge, M::ColorBurn, M::HardLight, M::SoftLight, M::Difference, M::Exclusion};
            WCE::BlendEffect mixed; mixed.Background(s.back); mixed.Foreground(one(r)); mixed.Mode(modes[mode]);
            s.session.DrawImage(mixed, r.X, r.Y, r, 1.0f, nearest, WC::CanvasComposite::BoundedCopy);
        }
    }

    /// Draw one record, once or at each place its stamp names, under the current state.
    /// `draw` is given a session whose transform is the record's.
    template <class F> void emit(CanvasRecord const& r, F const& draw) {
        static const WFN::float2 here{};
        const bool stamped = r.stamp >= 0;
        const WFN::float2* at = stamped ? list.places.data() + list.stamps[r.stamp].first : &here;
        const WFN::float2* end = at + (stamped ? (std::min)(list.stamps[r.stamp].count, list.places.size() - list.stamps[r.stamp].first) : 1);
        auto moved = [&](WFN::float2 by) { return stamped ? WFN::make_float3x2_translation(by) * now.transform : now.transform; };
        if (now.blend == 0) {
            auto& s = surfaces.back();
            // Every copy casts the same shadow, so one effect serves them all.
            WC::ICanvasImage shadow{nullptr};
            if (now.shade.on) shadow = cast(record([&](WC::CanvasDrawingSession const& to) { to.Transform(now.transform); draw(to); }));
            for (; at != end; ++at) {
                if (shadow) compose(shadow, WFN::transform_normal(*at, now.transform) + WFN::float2{now.shade.dx, now.shade.dy} * scale, 0);
                s.clip(); s.place(moved(*at)); draw(s.session);
            }
            return;
        }
        for (; at != end; ++at) {
            auto image = record([&](WC::CanvasDrawingSession const& to) { to.Transform(moved(*at)); draw(to); });
            if (now.shade.on) compose(cast(image), WFN::float2{now.shade.dx, now.shade.dy} * scale, now.blend);
            compose(image, {0, 0}, now.blend);
        }
    }

    /// The outline of a shape, for what no direct call draws.
    WCG::CanvasGeometry outline(CanvasRecord const& r) {
        const float* v = r.v;
        switch (r.shape) {
        case CanvasShape::Rect: return WCG::CanvasGeometry::CreateRectangle(device, v[0], v[1], v[2], v[3]);
        case CanvasShape::RoundRect: return WCG::CanvasGeometry::CreateRoundedRectangle(device, v[0], v[1], v[2], v[3], v[4], v[4]);
        case CanvasShape::Ellipse: {
            const WFN::float2 middle{v[0] + v[2] / 2, v[1] + v[3] / 2};
            if (!r.dashed) return WCG::CanvasGeometry::CreateEllipse(device, middle, v[2] / 2, v[3] / 2);
            // Direct2D starts an ellipse on the left. Every other toolkit's starts on the right,
            // which is where the first dash then is.
            WCG::CanvasPathBuilder path(device);
            path.BeginFigure({v[0] + v[2], middle.y});
            path.AddArc(middle, v[2] / 2, v[3] / 2, 0, 2 * 3.14159265358979323846f);
            path.EndFigure(WCG::CanvasFigureLoop::Closed);
            return WCG::CanvasGeometry::CreatePath(path);
        }
        case CanvasShape::Line: {
            WCG::CanvasPathBuilder path(device);
            path.BeginFigure({v[0], v[1]}); path.AddLine({v[2], v[3]}); path.EndFigure(WCG::CanvasFigureLoop::Open);
            return WCG::CanvasGeometry::CreatePath(path);
        }
        default: break;
        }
        auto& figure = list.figures[r.item];
        if (figure.geometry) return figure.geometry;
        if (r.shape == CanvasShape::Arc) {
            constexpr float radians = 3.14159265358979323846f / 180;
            const WFN::float2 middle{v[0] + v[2] / 2, v[1] + v[3] / 2};
            // The center and radii form of the arc handles full turns and either direction.
            WCG::CanvasPathBuilder path(device);
            path.BeginFigure({middle.x + v[2] / 2 * std::cos(v[4] * radians), middle.y + v[3] / 2 * std::sin(v[4] * radians)});
            path.AddArc(middle, v[2] / 2, v[3] / 2, v[4] * radians, v[5] * radians);
            path.EndFigure(WCG::CanvasFigureLoop::Open);
            return figure.geometry = WCG::CanvasGeometry::CreatePath(path);
        }
        auto& kept = canvas_shared(device).figures;
        if (figure.key) figure.geometry = kept.get(figure.key);
        if (!figure.geometry) {
            figure.geometry = canvas_figure(device, figure, list.points.data() + figure.at);
            if (figure.key) kept.put(figure.key, figure.geometry, figure.count + 32);
        }
        return figure.geometry;
    }
    /// The box a gradient's unit points measure: the shape's own, without the stroke's width.
    WF::Rect box(CanvasRecord const& r) const {
        const float* v = r.v;
        if (r.shape == CanvasShape::Line)
            return {(std::min)(v[0], v[2]), (std::min)(v[1], v[3]), std::abs(v[2] - v[0]), std::abs(v[3] - v[1])};
        if (r.shape == CanvasShape::Figure) return list.figures[r.item].box;
        return {v[0], v[1], v[2], v[3]};
    }
    /// What a record paints with. Drawings repeat a few ramps over many shapes, and a brush's
    /// ramp is what costs, so brushes are shared by ramp and moved to each shape as it is drawn.
    WCB::ICanvasBrush brush(CanvasRecord const& r) {
        if (r.gradient < 0) { ink.Color(r.color); return ink; }
        auto& g = list.gradients[r.gradient];
        auto& kept = canvas_shared(device).gradients;
        if (!g.brush) g.brush = kept.get(g.key);
        const auto in = box(r);
        if (g.kind == 1) {
            if (!g.brush) { g.brush = WCB::CanvasRadialGradientBrush(device, g.stops); kept.put(g.key, g.brush, 1); }
            auto radial = g.brush.as<WCB::CanvasRadialGradientBrush>();
            radial.Center({in.X + g.v[0] * in.Width, in.Y + g.v[1] * in.Height});
            radial.RadiusX(g.v[2] * in.Width); radial.RadiusY(g.v[2] * in.Height);
        } else {
            if (!g.brush) { g.brush = WCB::CanvasLinearGradientBrush(device, g.stops); kept.put(g.key, g.brush, 1); }
            auto linear = g.brush.as<WCB::CanvasLinearGradientBrush>();
            linear.StartPoint({in.X + g.v[0] * in.Width, in.Y + g.v[1] * in.Height});
            linear.EndPoint({in.X + g.v[2] * in.Width, in.Y + g.v[3] * in.Height});
        }
        return g.brush;
    }

    void shape(CanvasRecord const& r) {
        const float* v = r.v;
        const bool stroke = r.op == CanvasOp::Stroke;
        auto const& pen = r.pen < 0 ? plain_pen : list.pens[r.pen];
        if (r.gradient >= 0 && list.gradients[r.gradient].kind == 2) {
            // A conic stroke fills the stroke's own outline, dashes and caps included.
            auto const& g = list.gradients[r.gradient];
            const auto region = stroke ? outline(r).Stroke(r.width, pen) : outline(r);
            const auto in = box(r);
            emit(r, [&](WC::CanvasDrawingSession const& s) { canvas_conic(s, region, in, g.v[0], g.v[1], g.v[2], g.stops); });
            return;
        }
        const auto with = brush(r);
        const WF::Rect rect{v[0], v[1], v[2], v[3]};
        const WFN::float2 middle{v[0] + v[2] / 2, v[1] + v[3] / 2};
        switch (r.shape) {
        case CanvasShape::Rect:
            if (stroke) emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawRectangle(rect, with, r.width, pen); });
            else emit(r, [&](WC::CanvasDrawingSession const& s) { s.FillRectangle(rect, with); });
            break;
        case CanvasShape::RoundRect:
            if (stroke) emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawRoundedRectangle(rect, v[4], v[4], with, r.width, pen); });
            else emit(r, [&](WC::CanvasDrawingSession const& s) { s.FillRoundedRectangle(rect, v[4], v[4], with); });
            break;
        case CanvasShape::Ellipse:
            if (stroke && r.dashed) {
                const auto round = outline(r);
                emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawGeometry(round, with, r.width, pen); });
            } else if (stroke) emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawEllipse(middle, v[2] / 2, v[3] / 2, with, r.width, pen); });
            else emit(r, [&](WC::CanvasDrawingSession const& s) { s.FillEllipse(middle, v[2] / 2, v[3] / 2, with); });
            break;
        case CanvasShape::Line:
            emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawLine(v[0], v[1], v[2], v[3], with, r.width, pen); });
            break;
        default: {
            const auto geometry = outline(r);
            if (stroke) emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawGeometry(geometry, with, r.width, pen); });
            else emit(r, [&](WC::CanvasDrawingSession const& s) { s.FillGeometry(geometry, with); });
        }
        }
    }

    void text(CanvasRecord const& r) {
        auto& run = list.runs[r.item];
        if (!run.line) {
            auto& kept = canvas_shared(device).lines;
            std::string key(reinterpret_cast<const char*>(&r.width), sizeof r.width);
            key += std::to_string(run.weight) + (run.italic ? "i" : "r") + run.family + '\x1f' + run.text;
            run.line = kept.get(key);
            if (!run.line) {
                auto line = std::make_shared<CanvasLine>();
                line->layout = canvas_text(device, run.text, r.width, run.weight, run.italic, run.family);
                const auto bounds = line->layout.LayoutBoundsIncludingTrailingWhitespace();
                const auto lines = line->layout.LineMetrics();
                line->width = bounds.Width; line->height = bounds.Height; line->baseline = lines.empty() ? 0 : lines[0].Baseline;
                run.line = line;
                kept.put(key, line, 1);
            }
        }
        auto const& line = *run.line;
        const int across = r.mode / 4, down = r.mode % 4;
        const float x = r.v[0] - (across == 1 ? line.width / 2 : across == 2 ? line.width : 0);
        const float y = r.v[1] - (down == 1 ? line.height / 2 : down == 2 ? line.baseline : down == 3 ? line.height : 0);
        emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawTextLayout(line.layout, x, y, r.color); });
    }

    void image(CanvasRecord const& r) {
        const auto bitmap = canvas_image(device, r.bitmap);
        if (!bitmap) return;
        // The bitmap is created at 96 DPI, so its bounds are its pixels: the space a region names.
        const auto bounds = bitmap.Bounds();
        WF::Rect to{r.v[0], r.v[1], r.v[2], r.v[3]};
        if (r.op == CanvasOp::Tile) {
            if (!(bounds.Width > 0) || !(bounds.Height > 0)) return;
            WCB::CanvasImageBrush tiles(device, bitmap);
            tiles.ExtendX(WC::CanvasEdgeBehavior::Wrap); tiles.ExtendY(WC::CanvasEdgeBehavior::Wrap);
            tiles.Transform(WFN::make_float3x2_scale(r.v[4] / bounds.Width, r.v[5] / bounds.Height) * WFN::make_float3x2_translation(to.X, to.Y));
            emit(r, [&](WC::CanvasDrawingSession const& s) { s.FillRectangle(to, tiles); });
            return;
        }
        WF::Rect from = bounds;
        if (r.item >= 0) {
            // The region is clamped to the bitmap with its mapping into the rectangle kept
            // (day_spec::clamp_image_source); an empty intersection draws nothing.
            auto const& source = list.regions[r.item];
            from = shared(bounds, source);
            if (!(source.Width > 0) || !(source.Height > 0) || !(from.Width > 0) || !(from.Height > 0)) return;
            const float kx = to.Width / source.Width, ky = to.Height / source.Height;
            to = {to.X + (from.X - source.X) * kx, to.Y + (from.Y - source.Y) * ky, from.Width * kx, from.Height * ky};
        }
        const float opacity = std::clamp(r.v[4], 0.0f, 1.0f);
        emit(r, [&](WC::CanvasDrawingSession const& s) { s.DrawImage(bitmap, to, from, opacity); });
    }

    void clip(CanvasRecord const& r) {
        Clip c; c.transform = now.transform;
        c.rect = {r.v[0], r.v[1], r.v[2], r.v[3]};
        // An upright rectangle is a scissor; anything else is a mask in the shape of its outline.
        if (r.shape != CanvasShape::Rect || now.transform.m12 != 0 || now.transform.m21 != 0) c.geometry = outline(r);
        surfaces.back().clips.push_back(std::move(c));
    }

    void begin_layer(int index) {
        auto const& style = list.layers[index];
        auto const& under = surfaces.back();
        // What of the canvas the finished layer can show in, and how far off something in the
        // layer can be and still show there: three deviations of its blur, and of its shadow's.
        WF::Rect area = under.area;
        for (auto const& c : under.clips) area = shared(area, c.geometry ? c.geometry.ComputeBounds(c.transform) : canvas_through(c.rect, c.transform));
        float reach = style.blur * 1.5f;
        if (now.shade.on) reach += now.shade.blur * 1.5f + (std::max)(std::abs(now.shade.dx), std::abs(now.shade.dy));
        reach *= scale;
        Surface layer;
        layer.area = snapped({area.X - reach, area.Y - reach, (std::max)(area.Width + 2 * reach, 1.0f), (std::max)(area.Height + 2 * reach, 1.0f)});
        if (!style.reads_back || !offscreen(layer)) {
            layer.list = WC::CanvasCommandList(device);
            layer.session = layer.list.CreateDrawingSession(); layer.owned = true;
        }
        // A matrix that gives alpha to what is empty needs something there to give it to.
        if (style.adds_alpha) { layer.plain(); layer.session.FillRectangle(layer.area.X + layer.shift.x, layer.area.Y + layer.shift.y, layer.area.Width, layer.area.Height, color_argb(0)); }
        surfaces.push_back(std::move(layer));
        now.shade = {}; now.blend = 0;
    }

    /// Close the current layer and take its picture, its filters applied.
    WC::ICanvasImage finish_layer(CanvasLayerStyle const& style) {
        auto& layer = surfaces.back();
        layer.unclip(0); layer.session.Close(); layer.owned = false;
        const auto area = layer.area;
        WC::ICanvasImage image = layer.list;
        if (layer.front) image = record([&](WC::CanvasDrawingSession const& s) { s.DrawImage(layer.front, area.X, area.Y); });
        surfaces.pop_back();
        if (style.recolors) {
            // The default alpha mode: colors are divided by their alpha for the matrix and
            // multiplied by the new one afterwards.
            WCE::ColorMatrixEffect effect; effect.Source(image); effect.ColorMatrix(style.matrix); effect.ClampOutput(true); image = effect;
        }
        if (style.blur > 0) {
            WCE::GaussianBlurEffect effect; effect.Source(image); effect.BlurAmount((std::min)(style.blur / 2 * scale, 250.0f)); image = effect;
        }
        if (style.opacity < 1) { WCE::OpacityEffect effect; effect.Source(image); effect.Opacity(style.opacity); image = effect; }
        // An effect whatever the style, or Direct2D would play the list into what is under it and
        // the modes used in the layer would blend with that.
        WCE::CropEffect whole; whole.Source(image); whole.SourceRectangle(area);
        return whole;
    }

    void restore() {
        if (saved.empty()) return;
        const auto was = saved.back(); saved.pop_back();
        if (was.layer < 0) {
            auto& s = surfaces.back();
            s.unclip((std::min)(s.open.size(), was.clips));
            s.clips.erase(s.clips.begin() + std::ptrdiff_t(was.clips), s.clips.end());
            now = was.state;
            return;
        }
        auto const& style = list.layers[was.layer];
        const auto image = finish_layer(style);
        now = was.state;
        if (style.mask) {
            // What stays is what the mask covers: erase by everything the mask is not.
            const auto area = surfaces.back().area;
            compose(record([&](WC::CanvasDrawingSession const& s) {
                s.FillRectangle(area, color_argb(0xFF000000u));
                s.DrawImage(image, area.X, area.Y, area, 1.0f, WC::CanvasImageInterpolation::NearestNeighbor, WC::CanvasComposite::DestinationOut);
            }), {0, 0}, 7);
            return;
        }
        if (now.shade.on) compose(cast(image), WFN::float2{now.shade.dx, now.shade.dy} * scale, now.blend);
        compose(image, {0, 0}, now.blend);
    }

    void run() {
        for (auto const& r : list.records) {
            switch (r.op) {
            case CanvasOp::Fill: case CanvasOp::Stroke: shape(r); break;
            case CanvasOp::Text: text(r); break;
            case CanvasOp::Image: case CanvasOp::Tile: image(r); break;
            case CanvasOp::Save: saved.push_back({now, surfaces.back().clips.size(), -1}); break;
            case CanvasOp::Layer: saved.push_back({now, 0, r.item}); begin_layer(r.item); break;
            case CanvasOp::Restore: restore(); break;
            case CanvasOp::Concat: now.transform = WFN::float3x2{r.v[0], r.v[1], r.v[2], r.v[3], r.v[4], r.v[5]} * now.transform; break;
            case CanvasOp::Clip: clip(r); break;
            case CanvasOp::Shadow: now.shade = {r.color, r.v[0], r.v[1], r.v[2], r.color.A != 0}; break;
            case CanvasOp::Blend: now.blend = r.mode; break;
            }
        }
        // A layer the drawing left open still shows.
        while (!saved.empty()) restore();
        auto& last = surfaces.back();
        last.unclip(0);
        if (surfaces.size() > 1) {
            last.session.Close(); last.owned = false;
            auto& root = surfaces.front();
            root.plain(); root.session.DrawImage(last.front);
        }
    }
};

static void paint_canvas(WC::CanvasDrawingSession const& ds, CanvasDisplayList& ops, WF::Size size, float scale, CanvasScratch& scratch) {
    ops.prepare(ds.Device());
    CanvasPainter painter(ds, ops, scratch, size, scale);
    painter.run();
}

struct CanvasState {
    WCX::CanvasControl control{nullptr}; CanvasDisplayList ops; winrt::event_token draw;
    CanvasScratch scratch;
};
static std::map<void*,std::shared_ptr<CanvasState>> canvas_states;
static void canvas_forget(void* h) {
    auto it=canvas_states.find(h); if(it==canvas_states.end())return;
    it->second->control.Draw(it->second->draw);
    it->second->control.RemoveFromVisualTree();
    canvas_states.erase(it);
}
} // extern C++

/// The conic wedge arithmetic with no device behind it, for the crate's tests: the color at
/// `turn`, the number of wedge edges through `edges`, and the uniform step count returned.
int day_xaml_conic_probe(const double* offsets, const unsigned int* colors, int n, double reach,
                         double turn, unsigned int* color, int* edges) {
    std::vector<WCB::CanvasGradientStop> stops;
    for (int i = 0; i < n; ++i) stops.push_back({float(offsets[i]), color_argb(colors[i])});
    const auto c = conic_color(stops, turn);
    *color = (unsigned(c.A) << 24) | (unsigned(c.R) << 16) | (unsigned(c.G) << 8) | unsigned(c.B);
    const int steps = conic_steps(reach);
    *edges = int(conic_turns(stops, steps).size());
    return steps;
}

// The full route (docs/menus.md "The full route"). `KeyDown` names the keys that type nothing
// and the chords; `CharacterReceived` delivers the text, once, after the layout and the input
// method have composed it, so nothing is heard twice: a character that reached `KeyDown` under
// Ctrl or Alt never arrives there (Windows swallows it), and one that arrives there was never
// named here.
static std::string day_xaml_named_key(winrt::Windows::System::VirtualKey k) {
    using VK = winrt::Windows::System::VirtualKey;
    switch (k) {
        case VK::Left:  return "ArrowLeft";
        case VK::Right: return "ArrowRight";
        case VK::Up:    return "ArrowUp";
        case VK::Down:  return "ArrowDown";
        case VK::Enter: return "Enter";
        case VK::Tab:   return "Tab";
        case VK::Escape: return "Escape";
        case VK::Back:  return "Backspace";
        case VK::Delete: return "Delete";
        case VK::Home:  return "Home";
        case VK::End:   return "End";
        case VK::PageUp: return "PageUp";
        case VK::PageDown: return "PageDown";
        case VK::Insert: return "Insert";
        default: break;
    }
    if (k >= VK::F1 && k <= VK::F12) return "F" + std::to_string(static_cast<int>(k) - static_cast<int>(VK::F1) + 1);
    return std::string();
}

// AltGr is Ctrl+Alt to Windows, with the right Alt down: it types (the @ on a German layout),
// so it is not a chord, and `CharacterReceived` names what it typed.
static bool day_xaml_altgr_held() {
    return (GetKeyState(VK_CONTROL)&0x8000) && (GetKeyState(VK_RMENU)&0x8000);
}

// The character a virtual key names under a Ctrl or Alt chord: the letters cased by Shift, and
// every other key by what it types unshifted on the current layout (`MapVirtualKeyW`, so Ctrl+[
// names "[" and Ctrl+\ names "\" on a layout that has them where the US one does, and whatever
// the user's layout puts there otherwise). Empty for a key with no character of its own.
static std::string day_xaml_chord_name(winrt::Windows::System::VirtualKey k, int mods) {
    const UINT code = static_cast<UINT>(k);
    if (code >= 'A' && code <= 'Z') return std::string(1, static_cast<char>((mods & 1) ? code : code + 32));
    const UINT ch = MapVirtualKeyW(code, MAPVK_VK_TO_CHAR) & 0xffff;
    if (ch < 0x20 || ch == 0x7f) return std::string();
    return winrt::to_string(std::wstring(1, static_cast<wchar_t>(ch)));
}

} // extern "C"
extern "C++" {
static int day_key_mods() {
    return (GetKeyState(VK_SHIFT) & 0x8000 ? 1 : 0) | (GetKeyState(VK_CONTROL) & 0x8000 ? 2 : 0) |
           (GetKeyState(VK_MENU) & 0x8000 ? 4 : 0);
}

// Route keys that reach `host` to `cb(id, key, text, mods)`, `mods` carrying the phase bits
// (docs/menus.md). The short route: the arrows and digits while the node has a key handler; the
// full route (`handles_text`) names the keys that type nothing and the chords, and
// `CharacterReceived` delivers the text, once, after the layout and the input method have composed
// it, so nothing is heard twice: a character that reached `KeyDown` under Ctrl or Alt never
// arrives there (Windows swallows it), and one that arrives there was never named here. A held
// key repeats (`KeyStatus.WasKeyDown`); the release of a claimed key reports an up with the same
// name, the modifiers held at the release and no text.
static void day_attach_keys(UIElement const& host, void* h, unsigned long long id,
                            int (*handles)(unsigned long long), int (*handles_text)(unsigned long long),
                            void (*cb)(unsigned long long, const char*, const char*, int)) {
    auto ks = std::make_shared<DayKeyState>();
    g_key_states[h] = ks;
    host.KeyDown([id, handles, handles_text, cb, ks](auto const&, WUXIn::KeyRoutedEventArgs const& args) {
        int mods = day_key_mods();
        const int vk = static_cast<int>(args.Key());
        ks->last_vk = vk;
        if (!handles(id)) return;
        const int phase = args.KeyStatus().WasKeyDown ? kDayKeyRepeat : 0;
        if (handles_text(id)) {
            // Ctrl is both the primary key and the Control key here (docs/menus.md). A Win
            // key chord is the system's, and goes on its way.
            if ((GetKeyState(VK_LWIN) & 0x8000) || (GetKeyState(VK_RWIN) & 0x8000)) return;
            if (mods & 2) mods |= 8;
            const std::string named = day_xaml_named_key(args.Key());
            if (!named.empty()) {
                cb(id, named.c_str(), nullptr, mods | phase);
                ks->down[vk] = named;
                args.Handled(true);
                return;
            }
            // A chord names its key and types nothing; everything else types, and
            // `CharacterReceived` delivers it. AltGr types.
            if ((mods & (2 | 4)) && !day_xaml_altgr_held()) {
                const std::string key = day_xaml_chord_name(args.Key(), mods);
                if (!key.empty()) {
                    cb(id, key.c_str(), nullptr, mods | phase);
                    ks->down[vk] = key;
                }
                args.Handled(true);
            }
            return;
        }
        const char* key = day_xaml_key_name(args.Key(), mods);
        if (!key) return;
        cb(id, key, nullptr, mods | phase);
        ks->down[vk] = key;
        args.Handled(true);
    });
    host.KeyUp([id, handles_text, cb, ks](auto const&, WUXIn::KeyRoutedEventArgs const& args) {
        auto it = ks->down.find(static_cast<int>(args.Key()));
        if (it == ks->down.end()) return;
        const std::string key = it->second;
        ks->down.erase(it);
        int mods = day_key_mods();
        if ((mods & 2) && handles_text(id)) mods |= 8;
        cb(id, key.c_str(), nullptr, mods | kDayKeyUp);
        args.Handled(true);
    });
    // The text a key types, as text (the full route), the two halves of a surrogate pair joined
    // into the one character they spell.
    host.CharacterReceived([id, handles_text, cb, ks](auto const&, WUXIn::CharacterReceivedRoutedEventArgs const& args) {
        if (!handles_text(id)) return;
        const wchar_t c = args.Character();
        std::wstring text;
        if (c >= 0xd800 && c <= 0xdbff) { ks->pending_high = c; args.Handled(true); return; }
        if (c >= 0xdc00 && c <= 0xdfff) {
            if (!ks->pending_high) { args.Handled(true); return; }
            text.push_back(ks->pending_high); text.push_back(c); ks->pending_high = 0;
        } else {
            ks->pending_high = 0;
            if (c < 0x20 || c == 0x7f) return;
            text.push_back(c);
        }
        // Shift is the only modifier a typed character carries: an AltGr character typed
        // plainly as far as the piece is concerned, and a Ctrl or Alt chord never gets here.
        const int mods = (GetKeyState(VK_SHIFT) & 0x8000 ? 1 : 0);
        const int phase = args.KeyStatus().WasKeyDown ? kDayKeyRepeat : 0;
        const std::string utf8 = winrt::to_string(text);
        // One character names itself; a pair is one character too. Its release reports it.
        cb(id, utf8.c_str(), utf8.c_str(), mods | phase);
        if (ks->last_vk >= 0) ks->down[ks->last_vk] = utf8;
        args.Handled(true);
    });
    // A chord the piece claims wins over an application accelerator (docs/menus.md "The full
    // route"): XAML asks the focused element first, and a canvas that took the whole keyboard
    // says it handled the accelerator, so a terminal's Ctrl+C is the terminal's.
    host.ProcessKeyboardAccelerators([id, handles_text](auto const&, WUXIn::ProcessKeyboardAcceleratorEventArgs const& args) {
        if (!handles_text(id)) return;
        if ((GetKeyState(VK_LWIN) & 0x8000) || (GetKeyState(VK_RWIN) & 0x8000)) return;
        args.Handled(true);
    });
    // No up for a key held across a focus loss: the app stops held-key movement on the loss.
    host.LostFocus([host, ks](auto const&, WUX::RoutedEventArgs const& args) {
        if (day_same(args.OriginalSource(), host)) ks->down.clear();
    });
}
} // extern "C++"
extern "C" {

void* day_xaml_canvas_new(unsigned long long id, int (*handles)(unsigned long long),
                          int (*handles_text)(unsigned long long),
                          void (*cb)(unsigned long long,const char*,const char*,int)) {
    canvas_activate();
    auto state=std::make_shared<CanvasState>();
    state->control=WCX::CanvasControl();
    state->control.ClearColor(color_argb(0));
    state->control.IsHitTestVisible(false);
    state->control.UseSharedDevice(true);
    std::weak_ptr<CanvasState> weak=state;
    state->draw=state->control.Draw([weak](WCX::CanvasControl const& sender,WCX::CanvasDrawEventArgs const& args){
        if(auto state=weak.lock()) paint_canvas(args.DrawingSession(),state->ops,sender.Size(),1,state->scratch);
    });
    // No background: the canvas takes no pointer input until a recognizer or anything else that
    // needs it is attached (`day_hit_on`), so a decorative canvas over a control lets it click.
    WUXC::Grid surface;
    surface.Children().Append(state->control);
    WUXC::ContentControl host; host.IsTabStop(true);
    host.HorizontalContentAlignment(WUX::HorizontalAlignment::Stretch);
    host.VerticalContentAlignment(WUX::VerticalAlignment::Stretch); host.Content(surface);
    host.PointerPressed([](auto const& sender,auto const&){sender.template as<WUXC::Control>().Focus(WUX::FocusState::Pointer);});
    auto h=boxh(host);
    day_attach_keys(host,h,id,handles,handles_text,cb);
    canvas_states.emplace(h,state); return h;
}

void day_xaml_canvas_set_ops(void* h,const double* nums,int n,const char* texts,const double* geometry,int points) try {
    auto it=canvas_states.find(h); if(it==canvas_states.end())return;
    it->second->ops.assign(nums,n,texts,geometry,points); it->second->control.Invalidate();
} catch(winrt::hresult_error const& e) { std::fprintf(stderr,"day-toolkit-winui: canvas update failed: %ls\n",e.message().c_str()); }

int day_xaml_canvas_bitmap(unsigned long long id,const double* nums,int n,const char* texts,
                           const double* geometry,int points,int width,int height,double scale) try {
    auto device=canvas_device();
    WC::CanvasRenderTarget target(device,float(width),float(height),96);
    CanvasDisplayList ops; ops.assign(nums,n,texts,geometry,points);
    CanvasScratch scratch;
    auto ds=target.CreateDrawingSession(); ds.Clear(color_argb(0));
    paint_canvas(ds,ops,WF::Size{float(width),float(height)},float(scale),scratch); ds.Close();
    auto pixels=target.GetPixelBytes();
    auto size=target.SizeInPixels();
    if(size.Width!=unsigned(width)||size.Height!=unsigned(height))return 2;
    xaml_bitmaps()[id]=canvas_png({unsigned(width),unsigned(height),{pixels.begin(),pixels.end()}});
    canvas_images.erase(id);
    return 0;
} catch(winrt::hresult_error const& e) { std::fprintf(stderr,"day-toolkit-winui: bitmap render failed: %ls\n",e.message().c_str()); return 1; }
  catch(...) { return 1; }

unsigned char* day_xaml_encode_png(unsigned long long id,int fit_w,int fit_h,int* len) try {
    *len=0; auto it=xaml_bitmaps().find(id); if(it==xaml_bitmaps().end())return nullptr;
    auto bytes=canvas_png(canvas_decode(it->second,fit_w,fit_h));
    auto result=static_cast<unsigned char*>(malloc(bytes.size())); if(!result)return nullptr;
    memcpy(result,bytes.data(),bytes.size()); *len=static_cast<int>(bytes.size()); return result;
} catch(...) { return nullptr; }
void day_xaml_bytes_free(unsigned char* p) { free(p); }

int day_xaml_measure_text(const char* text,double size,int weight,int italic,const char* family,double* out) try {
    if(!(size>0)||!std::isfinite(size))return 1;
    auto layout=canvas_text(canvas_device(),text?text:"",float(size),weight,italic!=0,family?family:"");
    auto box=layout.LayoutBoundsIncludingTrailingWhitespace(); auto ink=layout.DrawBounds(); auto lines=layout.LineMetrics();
    out[0]=box.Width; out[1]=box.Height; out[2]=lines.empty()?0:lines[0].Baseline;
    // Measure H with the same format for cap ink height, including a bundled face.
    auto cap=canvas_text(canvas_device(),"H",float(size),weight,italic!=0,family?family:"").DrawBounds();
    out[3]=cap.Height; out[4]=ink.X; out[5]=ink.Y; out[6]=ink.Width; out[7]=ink.Height; return 0;
} catch(...) { return 1; }
