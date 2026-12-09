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

#if defined(_WIN32)
// Windows headers define min/max macros unless NOMINMAX is set.  Those macros
// corrupt CEF's std::numeric_limits calls when its headers are parsed by MSVC.
// Define this before including either Windows or CEF headers.
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

#include "include/cef_app.h"
#include "include/cef_browser.h"
#include "include/cef_client.h"
#include "include/cef_command_line.h"
#include "include/cef_life_span_handler.h"
#include "include/cef_load_handler.h"
#include "include/cef_render_handler.h"
#include "include/cef_task.h"
#include "include/base/cef_bind.h"
#include "include/base/cef_callback.h"
#include "include/wrapper/cef_closure_task.h"

#include <cctype>
#include <charconv>
#include <cstdio>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <optional>
#include <string>
#include <string_view>
#include <system_error>
#include <thread>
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
  std::optional<std::filesystem::path> cache_path;
  bool serve_stdio = false;
};

void PrintUsage() {
  std::cerr
      << "usage: fpasobrowser-cef-host [--url URL] [--width PIXELS] "
         "[--height PIXELS] [--cache-path DIRECTORY] "
         "(--dump-bmp PATH | --serve-stdio)\n";
}

template <typename Integer>
bool ParseStrictInteger(std::string_view text, Integer* value) {
  if (text.empty()) {
    return false;
  }
  const char* const begin = text.data();
  const char* const end = begin + text.size();
  const auto [next, error] = std::from_chars(begin, end, *value);
  return error == std::errc{} && next == end;
}

std::optional<int> ParseDimension(const char* value) {
  int parsed = 0;
  if (value != nullptr && ParseStrictInteger(value, &parsed) &&
      parsed >= 1 && parsed <= 16'384) {
    return parsed;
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
    } else if (argument == "--cache-path") {
      const char* cache_path = value();
      if (cache_path == nullptr) {
        return std::nullopt;
      }
      options.cache_path = std::filesystem::path(cache_path);
    } else if (argument == "--serve-stdio") {
      options.serve_stdio = true;
    } else if (argument == "--help" || argument == "-h") {
      PrintUsage();
      return std::nullopt;
    } else {
      std::cerr << "unknown option: " << argument << '\n';
      return std::nullopt;
    }
  }
  if (!options.dump_bmp && !options.serve_stdio) {
    std::cerr << "--dump-bmp or --serve-stdio is required\n";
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

std::string Base64Encode(const std::vector<std::uint8_t>& bytes) {
  static constexpr char kAlphabet[] =
      "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
  std::string encoded;
  encoded.reserve(((bytes.size() + 2U) / 3U) * 4U);
  for (std::size_t offset = 0; offset < bytes.size(); offset += 3U) {
    const auto first = bytes[offset];
    const auto second = offset + 1U < bytes.size() ? bytes[offset + 1U] : 0U;
    const auto third = offset + 2U < bytes.size() ? bytes[offset + 2U] : 0U;
    encoded.push_back(kAlphabet[first >> 2U]);
    encoded.push_back(kAlphabet[((first & 0x03U) << 4U) | (second >> 4U)]);
    encoded.push_back(offset + 1U < bytes.size()
                          ? kAlphabet[((second & 0x0fU) << 2U) | (third >> 6U)]
                          : '=');
    encoded.push_back(offset + 2U < bytes.size() ? kAlphabet[third & 0x3fU]
                                                  : '=');
  }
  return encoded;
}

std::optional<std::vector<std::uint32_t>> DecodeUtf8(
    const std::string& text) {
  std::vector<std::uint32_t> code_points;
  for (std::size_t offset = 0; offset < text.size();) {
    const auto first = static_cast<std::uint8_t>(text[offset]);
    std::uint32_t value = 0;
    std::size_t length = 0;
    if (first <= 0x7fU) {
      value = first;
      length = 1;
    } else if ((first & 0xe0U) == 0xc0U) {
      value = first & 0x1fU;
      length = 2;
    } else if ((first & 0xf0U) == 0xe0U) {
      value = first & 0x0fU;
      length = 3;
    } else if ((first & 0xf8U) == 0xf0U) {
      value = first & 0x07U;
      length = 4;
    } else {
      return std::nullopt;
    }
    if (offset + length > text.size()) {
      return std::nullopt;
    }
    for (std::size_t index = 1; index < length; ++index) {
      const auto byte = static_cast<std::uint8_t>(text[offset + index]);
      if ((byte & 0xc0U) != 0x80U) {
        return std::nullopt;
      }
      value = (value << 6U) | (byte & 0x3fU);
    }
    const bool overlong = (length == 2 && value < 0x80U) ||
                          (length == 3 && value < 0x800U) ||
                          (length == 4 && value < 0x10000U);
    if (overlong || value > 0x10ffffU ||
        (value >= 0xd800U && value <= 0xdfffU)) {
      return std::nullopt;
    }
    code_points.push_back(value);
    offset += length;
  }
  return code_points;
}

class HostApp final : public CefApp {
 public:
  void OnBeforeCommandLineProcessing(
      const CefString& /*process_type*/,
      CefRefPtr<CefCommandLine> command_line) override {
    // `CefSettings::no_sandbox` is the lifecycle-level setting. Propagate the
    // matching Chromium switch explicitly as well: CEF executes renderer and
    // GPU subprocesses before the browser process has initialized settings.
    // This is required for terminal/RDP deployments and constrained Linux
    // containers where user namespaces or the setuid sandbox are unavailable.
    command_line->AppendSwitch("no-sandbox");
    // fpasobrowser has no native browser window. Retain CEF's windowless
    // compositor rather than Chromium's separate `--headless` compositor:
    // on current Linux CEF builds the latter can load a page successfully but
    // suppress CefRenderHandler::OnPaint entirely.
    // Do not use `--disable-gpu`: it also disables the compositor that backs
    // CEF's OSR paint buffer and produces a valid-sized but black frame. The
    // CEF runtime ships SwiftShader specifically for systems without a usable
    // DRM/OpenGL device, such as RDP, containers and terminal multiplexers.
    command_line->AppendSwitchWithValue("use-gl", "angle");
    command_line->AppendSwitchWithValue("use-angle", "swiftshader");
#if defined(__linux__)
    // Chromium/CEF helper processes can otherwise abort with
    // "stack smashing detected" after Chromium changes the stack canary in a
    // forked process. This is the documented CEF Linux workaround for that
    // helper-process lifecycle bug (CEF issue #3912). It leaves ordinary
    // compiler stack protection enabled; it only prevents the incompatible
    // per-fork canary reset in this embedded-process setup.
    command_line->AppendSwitchWithValue("change-stack-guard-on-fork", "disable");
#endif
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

  void StartStdioProtocol() {
    if (!options_.serve_stdio || protocol_reader_started_) {
      return;
    }
    protocol_reader_started_ = true;
    CefRefPtr<OffscreenClient> self(this);
    std::thread([self] {
      std::string line;
      while (std::getline(std::cin, line)) {
        CefPostTask(TID_UI,
                    base::BindOnce(&OffscreenClient::ExecuteProtocolLine, self,
                                   std::move(line)));
      }
      CefPostTask(TID_UI,
                  base::BindOnce(&OffscreenClient::ExecuteProtocolLine, self,
                                 std::string("0\tquit")));
    }).detach();
  }

  void OnAfterCreated(CefRefPtr<CefBrowser> browser) override {
    browser_ = browser;
    // Ask CEF to allocate and paint the initial off-screen surface explicitly.
    // This is harmless for normal OSR startup and is needed by some Linux
    // compositor configurations that otherwise wait for the first resize.
    browser_->GetHost()->WasResized();
    browser_->GetHost()->Invalidate(PET_VIEW);
    std::cerr << "fpasobrowser-cef-host: browser created "
              << options_.width << 'x' << options_.height << '\n';
    if (options_.serve_stdio) {
      EmitProtocol("0\tready\tv1\t" + std::to_string(options_.width) + "\t" +
                   std::to_string(options_.height));
      StartStdioProtocol();
    }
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
                            bool can_go_back,
                            bool can_go_forward) override {
    if (browser_ && browser_->IsSame(browser)) {
      is_loading_ = is_loading;
      can_go_back_ = can_go_back;
      can_go_forward_ = can_go_forward;
      if (!is_loading) {
        main_frame_loaded_ = true;
        std::cerr << "fpasobrowser-cef-host: main frame load completed\n";
      }
    }
  }

  void OnLoadStart(CefRefPtr<CefBrowser> /*browser*/,
                   CefRefPtr<CefFrame> frame,
                   TransitionType /*transition_type*/) override {
    if (frame->IsMain()) {
      std::cerr << "fpasobrowser-cef-host: main frame load started "
                << frame->GetURL().ToString() << '\n';
    }
  }

  void OnLoadEnd(CefRefPtr<CefBrowser> /*browser*/,
                 CefRefPtr<CefFrame> frame,
                 int http_status_code) override {
    if (frame->IsMain()) {
      std::cerr << "fpasobrowser-cef-host: main frame load ended status="
                << http_status_code << '\n';
      InstallFocusIndicator(frame);
    }
  }

  void OnLoadError(CefRefPtr<CefBrowser> /*browser*/,
                   CefRefPtr<CefFrame> frame,
                   ErrorCode error_code,
                   const CefString& error_text,
                   const CefString& failed_url) override {
    if (frame->IsMain()) {
      std::cerr << "fpasobrowser-cef-host: main frame load error=" << error_code
                << " url=" << failed_url.ToString()
                << " detail=" << error_text.ToString() << '\n';
    }
  }

  void GetViewRect(CefRefPtr<CefBrowser> /*browser*/, CefRect& rect) override {
    rect = CefRect(0, 0, options_.width, options_.height);
  }

  bool GetScreenInfo(CefRefPtr<CefBrowser> /*browser*/,
                     CefScreenInfo& screen_info) override {
    // CEF's OSR contract requires a complete logical screen description.
    // Leaving this unset happens to work on some desktops, but on the Linux
    // headless/remote paths it can leave the compositor with a transparent
    // surface even though page loading and input both continue to work.
    screen_info.device_scale_factor = 1.0F;
    screen_info.rect = CefRect(0, 0, options_.width, options_.height);
    screen_info.available_rect = screen_info.rect;
    return true;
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
    if (!first_paint_logged_) {
      first_paint_logged_ = true;
      std::cerr << "fpasobrowser-cef-host: first view paint " << width << 'x'
                << height << '\n';
    }

    // The first off-screen paint can be Chromium's about:blank surface. Wait
    // until the requested main-frame load completed so a successful smoke test
    // proves a page frame was actually produced.
    if (!options_.serve_stdio && main_frame_loaded_ && !frame_written_) {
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
  // Many sites either suppress the browser focus outline or render it too
  // subtly to survive a terminal image transport. Inject a page-local style
  // after every top-level load so Tab and Shift+Tab have an unambiguous,
  // high-contrast visual target. This only changes presentation: it neither
  // queries the DOM nor returns page content through the sidecar protocol.
  static void InstallFocusIndicator(CefRefPtr<CefFrame> frame) {
    if (!frame) {
      return;
    }
    frame->ExecuteJavaScript(
        R"JS((() => {
          const id = 'fpasobrowser-visible-focus-indicator';
          if (document.getElementById(id)) return;
          const style = document.createElement('style');
          style.id = id;
          style.textContent =
            '*:focus { outline: 3px solid #00d9ff !important; '
            + 'outline-offset: 3px !important; '
            + 'box-shadow: 0 0 0 2px #001820, 0 0 0 5px #00d9ff !important; }';
          (document.head || document.documentElement).appendChild(style);
        })();)JS",
        frame->GetURL(), 0);
  }

  // Focus an ordinary page editor for the explicit `i` shortcut. Clicking a
  // field is handled by the native mouse path, but a direct focus request
  // needs to work on Google and pages that do not autofocus a search box.
  void FocusFirstEditable() {
    if (!browser_) {
      return;
    }
    browser_->GetHost()->SetFocus(true);
    browser_->GetMainFrame()->ExecuteJavaScript(
        "(() => { const target = document.querySelector("
        "'input:not([type=hidden]):not([disabled]), textarea:not([disabled]), "
        "[contenteditable=true]'); if (target) target.focus({preventScroll: true}); })();",
        browser_->GetMainFrame()->GetURL(), 0);
  }

  void EmitProtocol(const std::string& line) {
    std::cout << line << '\n' << std::flush;
  }

  static bool ParsePoint(const std::string& payload, int* x, int* y) {
    const auto separator = payload.find('\t');
    if (separator == std::string::npos ||
        payload.find('\t', separator + 1U) != std::string::npos) {
      return false;
    }
    int parsed_x = 0;
    int parsed_y = 0;
    if (!ParseStrictInteger(std::string_view(payload).substr(0, separator),
                            &parsed_x) ||
        !ParseStrictInteger(std::string_view(payload).substr(separator + 1U),
                            &parsed_y)) {
      return false;
    }
    *x = parsed_x;
    *y = parsed_y;
    return true;
  }

  static std::optional<std::pair<std::string, std::uint32_t>> ParseKey(
      const std::string& payload) {
    const auto separator = payload.find('\t');
    const auto name = payload.substr(0, separator);
    if (name.empty()) {
      return std::nullopt;
    }
    if (separator == std::string::npos) {
      return std::make_pair(name, 0U);
    }
    std::uint32_t modifiers = 0;
    if (!ParseStrictInteger(std::string_view(payload).substr(separator + 1U),
                            &modifiers) ||
        modifiers > 15U) {
      return std::nullopt;
    }
    return std::make_pair(name, modifiers);
  }

  static std::optional<int> KeyCodeForName(const std::string& name) {
    // DOM/CEF Windows virtual-key codes. These codes are platform-neutral at
    // this API boundary and are also what Chromium exposes to page handlers.
    if (name == "Enter") return 0x0d;
    if (name == "Backspace") return 0x08;
    if (name == "Tab") return 0x09;
    if (name == "Delete") return 0x2e;
    if (name == "ArrowLeft") return 0x25;
    if (name == "ArrowUp") return 0x26;
    if (name == "ArrowRight") return 0x27;
    if (name == "ArrowDown") return 0x28;
    if (name.size() == 1U) {
      const auto character = static_cast<unsigned char>(name[0]);
      if ((character >= 'A' && character <= 'Z') ||
          (character >= 'a' && character <= 'z')) {
        return static_cast<int>(std::toupper(character));
      }
    }
    return std::nullopt;
  }

  static std::uint32_t CefModifiers(std::uint32_t protocol_modifiers) {
    std::uint32_t modifiers = 0;
    if ((protocol_modifiers & 1U) != 0U) modifiers |= EVENTFLAG_SHIFT_DOWN;
    if ((protocol_modifiers & 2U) != 0U) modifiers |= EVENTFLAG_CONTROL_DOWN;
    if ((protocol_modifiers & 4U) != 0U) modifiers |= EVENTFLAG_ALT_DOWN;
    if ((protocol_modifiers & 8U) != 0U) modifiers |= EVENTFLAG_COMMAND_DOWN;
    return modifiers;
  }

  void SendNamedKey(const std::string& name, std::uint32_t modifiers) {
    const auto key_code = KeyCodeForName(name);
    if (!key_code || !browser_) {
      return;
    }
    // A terminal can deliver Tab without a preceding mouse click. Explicitly
    // give the off-screen WebContents keyboard focus before forwarding the
    // key so Chromium updates its normal focus order and paints the injected
    // visible-focus marker.
    browser_->GetHost()->SetFocus(true);
    CefKeyEvent event = {};
    event.type = KEYEVENT_RAWKEYDOWN;
    event.windows_key_code = *key_code;
    event.native_key_code = *key_code;
    event.modifiers = CefModifiers(modifiers);
    browser_->GetHost()->SendKeyEvent(event);
    event.type = KEYEVENT_KEYUP;
    browser_->GetHost()->SendKeyEvent(event);
  }

  bool SendText(const std::string& text) {
    const auto code_points = DecodeUtf8(text);
    if (!code_points || !browser_) {
      return false;
    }
    // Text can be sent immediately after terminal focus mode is enabled,
    // without a preceding native mouse click. Keep the OSR WebContents
    // focused just as SendNamedKey does, then request a compositor pass after
    // queuing the character events. This makes the next screenshot reflect
    // text input instead of waiting for a subsequent click or hover event.
    browser_->GetHost()->SetFocus(true);
    for (const auto code_point : *code_points) {
      const auto send_unit = [this](char16_t unit) {
        CefKeyEvent event = {};
        event.type = KEYEVENT_CHAR;
        event.windows_key_code = unit;
        event.native_key_code = unit;
        event.character = unit;
        event.unmodified_character = unit;
        browser_->GetHost()->SendKeyEvent(event);
      };
      if (code_point <= 0xffffU) {
        send_unit(static_cast<char16_t>(code_point));
      } else {
        const auto supplementary = code_point - 0x10000U;
        send_unit(static_cast<char16_t>(0xd800U + (supplementary >> 10U)));
        send_unit(static_cast<char16_t>(0xdc00U + (supplementary & 0x3ffU)));
      }
    }
    browser_->GetHost()->Invalidate(PET_VIEW);
    return true;
  }

  void ExecuteProtocolLine(std::string line) {
    const auto id_end = line.find('\t');
    if (id_end == std::string::npos) {
      EmitProtocol("0\terror\tmalformed request");
      return;
    }
    const auto command_end = line.find('\t', id_end + 1U);
    const std::string id = line.substr(0, id_end);
    const std::string command = line.substr(
        id_end + 1U,
        command_end == std::string::npos ? std::string::npos
                                         : command_end - id_end - 1U);
    const std::string payload = command_end == std::string::npos
                                    ? std::string()
                                    : line.substr(command_end + 1U);
    // stdin EOF queues one final `quit`. Do not turn that normal shutdown
    // cleanup into a misleading protocol error after an explicit `quit`.
    if (command == "quit" && closing_) {
      return;
    }
    if (command == "ping") {
      EmitProtocol(id + "\tok\tpong");
      return;
    }
    if (command == "screenshot") {
      if (painted_frame_.empty() || painted_width_ <= 0 || painted_height_ <= 0) {
        EmitProtocol(id + "\terror\tno frame is available yet");
        return;
      }
      EmitProtocol(id + "\tframe\t" + std::to_string(painted_width_) + "\t" +
                   std::to_string(painted_height_) + "\tbgra\t" +
                   Base64Encode(painted_frame_));
      return;
    }
    if (!browser_) {
      EmitProtocol(id + "\terror\tbrowser is not ready");
      return;
    }
    if (command == "navigate") {
      if (payload.empty()) {
        EmitProtocol(id + "\terror\tnavigate requires a URL");
        return;
      }
      browser_->GetMainFrame()->LoadURL(payload);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "reload") {
      browser_->Reload();
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "back") {
      browser_->GoBack();
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "forward") {
      browser_->GoForward();
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "url") {
      EmitProtocol(id + "\turl\t" + browser_->GetMainFrame()->GetURL().ToString());
      return;
    }
    if (command == "state") {
      EmitProtocol(id + "\tstate\t" + browser_->GetMainFrame()->GetURL().ToString() +
                   "\t" + (can_go_back_ ? "1" : "0") + "\t" +
                   (can_go_forward_ ? "1" : "0") + "\t" +
                   (is_loading_ ? "1" : "0"));
      return;
    }
    if (command == "focus") {
      FocusFirstEditable();
      // CEF schedules DOM focus in the renderer. Do not wait for that work:
      // waiting here made the terminal timeout and mark a healthy browser as
      // disconnected while a page was loading. Rust enters input mode for an
      // explicit `i` request regardless of this conservative state.
      EmitProtocol(id + "\tok\tother\t");
      return;
    }
    if (command == "blur") {
      browser_->GetHost()->SetFocus(false);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "text") {
      if (payload.empty() || !SendText(payload)) {
        EmitProtocol(id + "\terror\ttext requires valid UTF-8");
        return;
      }
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "key") {
      const auto key = ParseKey(payload);
      if (!key || !KeyCodeForName(key->first)) {
        EmitProtocol(id + "\terror\tunsupported key");
        return;
      }
      SendNamedKey(key->first, key->second);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "click") {
      int x = 0;
      int y = 0;
      if (!ParsePoint(payload, &x, &y)) {
        EmitProtocol(id + "\terror\tclick requires x and y");
        return;
      }
      CefMouseEvent event = {};
      event.x = x;
      event.y = y;
      auto host = browser_->GetHost();
      host->SetFocus(true);
      host->SendMouseMoveEvent(event, false);
      host->SendMouseClickEvent(event, MBT_LEFT, false, 1);
      host->SendMouseClickEvent(event, MBT_LEFT, true, 1);
      // Native click focus is handled asynchronously by Chromium. Report a
      // pending input target immediately rather than inspecting the DOM or
      // blocking the request/response stream during page navigation.
      EmitProtocol(id + "\tok\tpending\t");
      return;
    }
    if (command == "move") {
      int x = 0;
      int y = 0;
      if (!ParsePoint(payload, &x, &y)) {
        EmitProtocol(id + "\terror\tmove requires x and y");
        return;
      }
      CefMouseEvent event = {};
      event.x = x;
      event.y = y;
      browser_->GetHost()->SendMouseMoveEvent(event, false);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "scroll") {
      int delta_y = 0;
      if (!ParseStrictInteger(payload, &delta_y)) {
        EmitProtocol(id + "\terror\tscroll requires an integer delta");
        return;
      }
      CefMouseEvent event = {};
      event.x = options_.width / 2;
      event.y = options_.height / 2;
      browser_->GetHost()->SendMouseWheelEvent(event, 0, delta_y);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "resize") {
      int width = 0;
      int height = 0;
      if (!ParsePoint(payload, &width, &height) || width < 1 || height < 1 ||
          width > 16'384 || height > 16'384) {
        EmitProtocol(id + "\terror\tresize requires valid width and height");
        return;
      }
      options_.width = width;
      options_.height = height;
      browser_->GetHost()->WasResized();
      browser_->GetHost()->Invalidate(PET_VIEW);
      EmitProtocol(id + "\tok");
      return;
    }
    if (command == "quit") {
      closing_ = true;
      EmitProtocol(id + "\tok");
      browser_->GetHost()->CloseBrowser(false);
      return;
    }
    EmitProtocol(id + "\terror\tunknown command");
  }

  Options options_;
  CefRefPtr<CefBrowser> browser_;
  bool main_frame_loaded_ = false;
  bool frame_written_ = false;
  bool first_paint_logged_ = false;
  bool protocol_reader_started_ = false;
  bool closing_ = false;
  bool is_loading_ = true;
  bool can_go_back_ = false;
  bool can_go_forward_ = false;
  int painted_width_ = 0;
  int painted_height_ = 0;
  std::vector<std::uint8_t> painted_frame_;

  IMPLEMENT_REFCOUNTING(OffscreenClient);
};

bool IsCefSubprocess(int argc, char* argv[]) {
  for (int index = 1; index < argc; ++index) {
    const std::string_view argument(argv[index]);
    if (argument == "--type" || argument.rfind("--type=", 0) == 0U) {
      return true;
    }
  }
  return false;
}

void SilenceCefSubprocessStdout() {
  // The parent host's stdout is a strict request/response protocol. Chromium
  // re-executes this same binary for renderer, GPU and utility processes, and
  // those processes inherit its file descriptors. Route their incidental
  // startup text away from the protocol (notably profile-lock notices).
#if defined(_WIN32)
  const auto result = std::freopen("NUL", "w", stdout);
#else
  const auto result = std::freopen("/dev/null", "w", stdout);
#endif
  (void)result;
}

}  // namespace

int main(int argc, char* argv[]) {
  if (IsCefSubprocess(argc, argv)) {
    SilenceCefSubprocessStdout();
  }
#if defined(_WIN32)
  CefMainArgs main_args(::GetModuleHandle(nullptr));
#else
  CefMainArgs main_args(argc, argv);
#endif
  CefRefPtr<HostApp> app = new HostApp;
  // Chromium re-executes this binary for zygote, GPU, renderer and utility
  // processes, passing `--type=...` and private switches. Let CEF consume
  // those arguments before parsing the host's main-process-only CLI.
  const int subprocess_exit_code = CefExecuteProcess(main_args, app, nullptr);
  if (subprocess_exit_code >= 0) {
    return subprocess_exit_code;
  }

  const auto options = ParseOptions(argc, argv);
  if (!options) {
    return 64;
  }

  std::error_code executable_error;
  const auto executable_path =
      std::filesystem::weakly_canonical(std::filesystem::absolute(argv[0]),
                                        executable_error);
  if (executable_error) {
    std::cerr << "fpasobrowser-cef-host: could not resolve executable path: "
              << executable_error.message() << '\n';
    return 1;
  }
  const auto runtime_directory = executable_path.parent_path();
  const auto cache_path = options->cache_path.value_or(
      std::filesystem::temp_directory_path() / "fpasobrowser-cef-cache");
  std::filesystem::create_directories(cache_path, executable_error);
  if (executable_error) {
    std::cerr << "fpasobrowser-cef-host: could not create cache directory "
              << cache_path << ": " << executable_error.message() << '\n';
    return 1;
  }
  const auto absolute_cache_path =
      std::filesystem::absolute(cache_path, executable_error);
  if (executable_error) {
    std::cerr << "fpasobrowser-cef-host: could not resolve cache directory "
              << cache_path << ": " << executable_error.message() << '\n';
    return 1;
  }

  CefSettings settings;
  settings.no_sandbox = true;
  settings.windowless_rendering_enabled = true;
  settings.log_severity = LOGSEVERITY_WARNING;
  // CEF defaults resource paths relative to the current working directory.
  // The Rust launcher may be invoked from any directory, so bind resources to
  // the verified runtime staged beside this executable instead. macOS keeps
  // CEF resources inside its framework rather than beside the host binary.
  auto resources_directory = runtime_directory;
#if defined(__APPLE__)
  const auto framework_resources =
      runtime_directory / "Chromium Embedded Framework.framework" / "Resources";
  if (std::filesystem::is_directory(framework_resources)) {
    resources_directory = framework_resources;
  }
#endif
  CefString(&settings.resources_dir_path) = resources_directory.string();
  CefString(&settings.locales_dir_path) =
      (resources_directory / "locales").string();
  CefString(&settings.root_cache_path) = absolute_cache_path.string();

  if (!CefInitialize(main_args, settings, app, nullptr)) {
    std::cerr << "fpasobrowser-cef-host: CefInitialize failed\n";
    return 1;
  }

  CefWindowInfo window_info;
  window_info.SetAsWindowless(0);
  CefBrowserSettings browser_settings;
  browser_settings.windowless_frame_rate = 30;
  browser_settings.background_color = CefColorSetARGB(255, 255, 255, 255);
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
