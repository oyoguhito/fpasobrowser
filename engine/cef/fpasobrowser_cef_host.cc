// SPDX-License-Identifier: MIT
//
// Minimal CEF off-screen host smoke test.
//
// This is deliberately a native C++ process rather than an FFI binding: CEF
// owns its UI/event-loop thread and starts Chromium subprocesses.  The Rust
// terminal client will talk to this process over a small protocol in the next
// migration step.  Keeping this real paint path independently executable lets
// CI prove that a downloaded CEF runtime can create an off-screen Chromium
// surface before it becomes fpasobrowser's default engine.

#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/cef_command_line.h"
#include "include/cef_life_span_handler.h"
#include "include/cef_load_handler.h"
#include "include/cef_render_handler.h"

#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <optional>
#include <string>
#include <utility>
#include <vector>

namespace {

constexpr int kDefaultWidth = 960;
constexpr int kDefaultHeight = 540;

struct Options {
  int width = kDefaultWidth;
  int height = kDefaultHeight;
  std::string url = "https://www.google.com/";
  std::optional<std::filesystem::path> dump_bmp;
};

void PrintUsage() {
  std::cerr
      << "usage: fpasobrowser-cef-host [--url URL] [--width PIXELS] "
         "[--height PIXELS] --dump-bmp PATH\n";
}

std::optional<int> ParseDimension(const char* value) {
  try {
    const int parsed = std::stoi(value);
    if (parsed >= 1 && parsed <= 16'384) {
      return parsed;
    }
  } catch (const std::exception&) {
  }
  return std::nullopt;
}

std::optional<Options> ParseOptions(int argc, char* argv[]) {
  Options options;
  for (int index = 1; index < argc; ++index) {
    const std::string argument = argv[index];
    const auto value = [&]() -> const char* {
      if (++index >= argc) {
        return nullptr;
      }
      return argv[index];
    };
    if (argument == "--url") {
      const char* url = value();
      if (url == nullptr) {
        return std::nullopt;
      }
      options.url = url;
    } else if (argument == "--width") {
      const char* width = value();
      const auto parsed = width == nullptr ? std::nullopt : ParseDimension(width);
      if (!parsed) {
        return std::nullopt;
      }
      options.width = *parsed;
    } else if (argument == "--height") {
      const char* height = value();
      const auto parsed = height == nullptr ? std::nullopt : ParseDimension(height);
      if (!parsed) {
        return std::nullopt;
      }
      options.height = *parsed;
    } else if (argument == "--dump-bmp") {
      const char* dump_bmp = value();
      if (dump_bmp == nullptr) {
        return std::nullopt;
      }
      options.dump_bmp = std::filesystem::path(dump_bmp);
    } else if (argument == "--help" || argument == "-h") {
      PrintUsage();
      return std::nullopt;
    } else {
      std::cerr << "unknown option: " << argument << '\n';
      return std::nullopt;
    }
  }
  if (!options.dump_bmp) {
    std::cerr << "--dump-bmp is required for the smoke test\n";
    return std::nullopt;
  }
  return options;
}

#pragma pack(push, 1)
struct BitmapFileHeader {
  std::uint16_t signature = 0x4d42;  // BM
  std::uint32_t file_size = 0;
  std::uint16_t reserved1 = 0;
  std::uint16_t reserved2 = 0;
  std::uint32_t pixel_offset = 54;
};

struct BitmapInfoHeader {
  std::uint32_t header_size = 40;
  std::int32_t width = 0;
  std::int32_t height = 0;  // Negative means rows are stored top-to-bottom.
  std::uint16_t planes = 1;
  std::uint16_t bit_count = 32;
  std::uint32_t compression = 0;
  std::uint32_t image_size = 0;
  std::int32_t x_pixels_per_meter = 2'835;
  std::int32_t y_pixels_per_meter = 2'835;
  std::uint32_t colors_used = 0;
  std::uint32_t colors_important = 0;
};
#pragma pack(pop)

bool WriteBgraBitmap(const std::filesystem::path& path,
                     int width,
                     int height,
                     const std::vector<std::uint8_t>& pixels) {
  const auto required = static_cast<std::size_t>(width) *
                        static_cast<std::size_t>(height) * 4U;
  if (width <= 0 || height <= 0 || pixels.size() != required) {
    std::cerr << "CEF returned an invalid paint buffer\n";
    return false;
  }
  std::error_code error;
  if (const auto parent = path.parent_path(); !parent.empty()) {
    std::filesystem::create_directories(parent, error);
    if (error) {
      std::cerr << "could not create " << parent << ": " << error.message() << '\n';
      return false;
    }
  }
  BitmapFileHeader file_header;
  BitmapInfoHeader info_header;
  info_header.width = width;
  info_header.height = -height;
  info_header.image_size = static_cast<std::uint32_t>(required);
  file_header.file_size = file_header.pixel_offset + info_header.image_size;
  std::ofstream output(path, std::ios::binary | std::ios::trunc);
  output.write(reinterpret_cast<const char*>(&file_header), sizeof(file_header));
  output.write(reinterpret_cast<const char*>(&info_header), sizeof(info_header));
  output.write(reinterpret_cast<const char*>(pixels.data()),
               static_cast<std::streamsize>(pixels.size()));
  if (!output) {
    std::cerr << "could not write CEF frame to " << path << '\n';
    return false;
  }
  return true;
}

class HostApp final : public CefApp {
 public:
  void OnBeforeCommandLineProcessing(
      const CefString& /*process_type*/,
      CefRefPtr<CefCommandLine> command_line) override {
    // fpasobrowser has no native browser window: Chromium must retain its
    // off-screen compositor even in a terminal, an SSH session, or a Herdr
    // pane without an X/Wayland display. CEF forwards these to every Chromium
    // process it starts.
    command_line->AppendSwitch("headless");
    command_line->AppendSwitch("disable-gpu");
    command_line->AppendSwitch("disable-gpu-compositing");
  }

 private:
  IMPLEMENT_REFCOUNTING(HostApp);
};

class OffscreenClient final : public CefClient,
                              public CefLifeSpanHandler,
                              public CefLoadHandler,
                              public CefRenderHandler {
 public:
  explicit OffscreenClient(Options options) : options_(std::move(options)) {}

  CefRefPtr<CefLifeSpanHandler> GetLifeSpanHandler() override { return this; }
  CefRefPtr<CefLoadHandler> GetLoadHandler() override { return this; }
  CefRefPtr<CefRenderHandler> GetRenderHandler() override { return this; }

  void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
    browser_ = browser;
    std::cerr << "fpasobrowser-cef-host: browser created "
              << options_.width << 'x' << options_.height << '\n';
  }

  void OnBeforeClose(CefRefPtr<CefBrowser> browser) override {
    if (browser_ && browser_->IsSame(browser)) {
      browser_ = nullptr;
      // Browser teardown is asynchronous. Quitting only after CEF confirms
      // this callback keeps `CefShutdown` on the supported lifecycle path.
      CefQuitMessageLoop();
    }
  }

  void OnLoadingStateChange(CefRefPtr<CefBrowser> browser,
                            bool is_loading,
                            bool /*can_go_back*/,
                            bool /*can_go_forward*/) override {
    if (!is_loading && browser_ && browser_->IsSame(browser)) {
      main_frame_loaded_ = true;
    }
  }

  void GetViewRect(CefRefPtr<CefBrowser> /*browser*/, CefRect& rect) override {
    rect = CefRect(0, 0, options_.width, options_.height);
  }

  void OnPaint(CefRefPtr<CefBrowser> /*browser*/,
               PaintElementType type,
               const RectList& /*dirty_rects*/,
               const void* buffer,
               int width,
               int height) override {
    if (type != PET_VIEW || !buffer || width <= 0 || height <= 0) {
      return;
    }
    const auto byte_count = static_cast<std::size_t>(width) *
                            static_cast<std::size_t>(height) * 4U;
    painted_frame_.resize(byte_count);
    std::memcpy(painted_frame_.data(), buffer, byte_count);
    painted_width_ = width;
    painted_height_ = height;

    // The first off-screen paint can be Chromium's about:blank surface. Wait
    // until the requested main-frame load completed so a successful smoke test
    // proves a page frame was actually produced.
    if (main_frame_loaded_ && !frame_written_) {
      frame_written_ = WriteBgraBitmap(*options_.dump_bmp, painted_width_,
                                       painted_height_, painted_frame_);
      std::cerr << "fpasobrowser-cef-host: "
                << (frame_written_ ? "captured" : "failed to capture")
                << " frame " << painted_width_ << 'x' << painted_height_ << '\n';
      if (browser_) {
        browser_->GetHost()->CloseBrowser(false);
      }
    }
  }

 private:
  Options options_;
  CefRefPtr<CefBrowser> browser_;
  bool main_frame_loaded_ = false;
  bool frame_written_ = false;
  int painted_width_ = 0;
  int painted_height_ = 0;
  std::vector<std::uint8_t> painted_frame_;

  IMPLEMENT_REFCOUNTING(OffscreenClient);
};

}  // namespace

int main(int argc, char* argv[]) {
  const auto options = ParseOptions(argc, argv);
  if (!options) {
    return 64;
  }

  CefMainArgs main_args(argc, argv);
  CefRefPtr<HostApp> app = new HostApp;
  const int subprocess_exit_code = CefExecuteProcess(main_args, app, nullptr);
  if (subprocess_exit_code >= 0) {
    return subprocess_exit_code;
  }

  CefSettings settings;
  settings.no_sandbox = true;
  settings.windowless_rendering_enabled = true;
  settings.log_severity = LOGSEVERITY_WARNING;

  if (!CefInitialize(main_args, settings, app, nullptr)) {
    std::cerr << "fpasobrowser-cef-host: CefInitialize failed\n";
    return 1;
  }

  CefWindowInfo window_info;
  window_info.SetAsWindowless(0);
  CefBrowserSettings browser_settings;
  browser_settings.windowless_frame_rate = 30;
  CefRefPtr<OffscreenClient> client = new OffscreenClient(*options);
  CefRefPtr<CefBrowser> browser = CefBrowserHost::CreateBrowserSync(
      window_info, client, options->url, browser_settings, nullptr, nullptr);
  if (!browser) {
    std::cerr << "fpasobrowser-cef-host: CreateBrowserSync failed\n";
    CefShutdown();
    return 1;
  }

  CefRunMessageLoop();
  browser = nullptr;
  client = nullptr;
  CefShutdown();
  return 0;
}
