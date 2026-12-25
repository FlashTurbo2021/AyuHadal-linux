// SPDX-License-Identifier: LGPL-3.0-only
// A native adapter for TDLib-managed Telegram conference encryption. Linked against
// the unmodified official NTgCalls 3.0.7 static library, using its public C++
// GroupCall, GroupConnection and E2EEncryptor interfaces. No cryptography here:
// authenticated frame encryption / decryption is delegated to the logged-in
// TDLib session. A denied or timed-out callback returns an empty result, for
// which upstream FrameTransformer drops the frame. Never call a plaintext path.
#include <ntgcalls/instances/group_call.hpp>
#include <wrtc/interfaces/response_payload.hpp>
#include <wrtc/interfaces/media/e2e_encryptor.hpp>
#include <wrtc/models/ssrc_mapping.hpp>
#include <rtc_base/logging.h>
#include "../include/ntgcalls.h"
#include "bridge_crypto.hpp"
#include <atomic>
#include <cstring>
#include <stdexcept>

#define EXPORT extern "C" __declspec(dllexport)
namespace {
using Group = ntgcalls::instances::GroupCall;
using Stream = ntgcalls::media::StreamManager;
using Media = ntgcalls::media::BaseMediaDescription::MediaSource;
using hadal_e2e::Bridge;
using hadal_e2e::Crypt;
class Conference final : public Group {
    Bridge crypto_;
public:
    Conference(wrtc::utils::SafeThread& thread, Crypt fn, void* user) : Group(thread), crypto_(fn, user) {}
    Type type() const override { return Type::Conference; }
    std::string prepare(const std::function<void(wrtc::models::ParticipantsRequest)>& participants) {
        auto payload = init();
        auto group = safe<wrtc::interfaces::GroupConnection>(connection_);
        group->set_e2e_encryptor(&crypto_);
        group->on_request_participants(participants);
        return payload;
    }
    void connect_rtc(const std::string& payload) {
        wrtc::interfaces::ResponsePayload response(payload);
        if (response.is_rtmp || response.is_stream) throw std::runtime_error("Non-RTC E2E transport rejected");
        Group::connect(payload, false);
        if (get_connection_mode() != wrtc::ConnectionMode::Rtc) throw std::runtime_error("E2E transport must be RTC");
    }
    void update_mappings(const std::vector<wrtc::models::SsrcMapping>& mappings) {
        safe<wrtc::interfaces::GroupConnection>(connection_)->update_audio_ssrc_mappings(mappings);
    }
    void stop() override {
        crypto_.revoke();
        if (connection_) safe<wrtc::interfaces::GroupConnection>(connection_)->on_request_participants(nullptr);
        Group::stop();
    }
    std::string init_presentation() override {
        // Follow upstream ConferenceCall::init_presentation: only RTC, with
        // the SAME authenticated TDLib callback installed before channel creation.
        auto payload = Group::init_presentation();
        const auto presentation = presentation_connection();
        if (!presentation) throw std::runtime_error("Presentation connection missing");
        presentation->set_e2e_encryptor(&crypto_);
        return payload;
    }
    void connect_presentation(const std::string& payload) {
        wrtc::interfaces::ResponsePayload response(payload);
        if (response.is_rtmp || response.is_stream || !presentation_connection())
            throw std::runtime_error("Non-RTC E2E presentation prohibited");
        Group::connect(payload, true);
        if (presentation_connection()->get_connection_mode()!=wrtc::ConnectionMode::Rtc)
            throw std::runtime_error("E2E presentation requires RTC");
    }
};
struct Handle {
    int64_t local_id;
    std::unique_ptr<wrtc::utils::SafeThread> worker;
    std::shared_ptr<Conference> call;
    std::atomic<bool> stopped{false}; bool prepared=false; bool connected=false; bool presentation=false; bool presentation_connected=false;
    ntg_connection_change_callback_cb connection=nullptr;
    ntg_frames_callback_cb frames=nullptr;
    ntg_stream_end_callback_cb end=nullptr;
    ntg_request_participants_callback_cb participants=nullptr;
    void* userdata=nullptr;
    Handle(int64_t id, Crypt crypt, void* crypto_context) : local_id(id) {
        // These are this DLL's independent WebRTC logging globals. No media,
        // keys, ICE credentials or peer data are written to logs.
        webrtc::LogMessage::LogToDebug(webrtc::LS_NONE);
        webrtc::LogMessage::SetLogToStderr(false);
        worker = wrtc::utils::SafeThread::Create();
        worker->SetName("HadalE2E", nullptr);
        worker->Start();
        call = std::make_shared<Conference>(*worker, crypt, crypto_context);
    }
    void close() {
        if (stopped.exchange(true)) return;
        if (call) {
            try { call->on_stream_end(nullptr); call->on_frames(nullptr); call->on_connection_change(nullptr); call->stop(); } catch (...) {}
        }
        if (worker) worker->Stop();
        call.reset();
        worker.reset();
    }
    ~Handle() { close(); }
    ntg_instance* as_callback_handle() { return reinterpret_cast<ntg_instance*>(this); }
};
bool active(Handle* h) { return h && !h->stopped.load(); }
ntg_connection_state connection_state(ntgcalls::ConnectionInfo::State s) {
    using State = ntgcalls::ConnectionInfo::State;
    switch (s) {
        case State::Connecting: return NTG_CONNECTION_STATE_CONNECTING;
        case State::Connected: return NTG_CONNECTION_STATE_CONNECTED;
        case State::Failed: return NTG_CONNECTION_STATE_FAILED;
        case State::Timeout: return NTG_CONNECTION_STATE_TIMEOUT;
        default: return NTG_CONNECTION_STATE_CLOSED;
    }
}
ntg_video_rotation rotation(webrtc::VideoRotation value) {
    switch (value) {
        case webrtc::kVideoRotation_90: return NTG_VIDEO_ROTATION_VIDEO_ROTATION_90;
        case webrtc::kVideoRotation_180: return NTG_VIDEO_ROTATION_VIDEO_ROTATION_180;
        case webrtc::kVideoRotation_270: return NTG_VIDEO_ROTATION_VIDEO_ROTATION_270;
        default: return NTG_VIDEO_ROTATION_VIDEO_ROTATION_0;
    }
}
std::optional<ntgcalls::media::AudioDescription> audio(const ntg_audio_description* v) {
    if (!v) return std::nullopt;
    if (v->media_source != NTG_MEDIA_SOURCE_DEVICE || !v->input) throw std::invalid_argument("Audio requires device");
    return ntgcalls::media::AudioDescription(Media::Device, v->sample_rate, v->channel_count, v->input, v->keep_open);
}
std::optional<ntgcalls::media::VideoDescription> video(const ntg_video_description* v) {
    if (!v) return std::nullopt;
    if (!v->input) throw std::invalid_argument("Invalid video source");
    Media source;
    if (v->media_source == NTG_MEDIA_SOURCE_DEVICE) source = Media::Device;
    else if (v->media_source == NTG_MEDIA_SOURCE_EXTERNAL) source = Media::External;
    else throw std::invalid_argument("Video requires device or external sink");
    return ntgcalls::media::VideoDescription(source, v->width, v->height, v->fps, v->input, v->keep_open);
}
} // namespace
EXPORT Handle* hadal_e2e_create(int64_t local_id, Crypt crypt, void* crypto_context) noexcept {
    if (!local_id || !crypt || !crypto_context) return nullptr;
    try { return new Handle(local_id, crypt, crypto_context); } catch (...) { return nullptr; }
}
EXPORT void hadal_e2e_destroy(Handle* h) noexcept { try { delete h; } catch (...) {} }
EXPORT int32_t hadal_e2e_prepare(Handle* h, ntg_connection_change_callback_cb conn, ntg_frames_callback_cb frames,
                               ntg_stream_end_callback_cb end, ntg_request_participants_callback_cb participants,
                               void* userdata, char** payload) noexcept {
    if (!active(h) || h->prepared || !conn || !frames || !end || !participants || !userdata || !payload) return -1;
    *payload = nullptr;
    try {
        h->connection = conn; h->frames = frames; h->end = end; h->participants = participants; h->userdata = userdata;
        h->call->on_connection_change([h](ntgcalls::ConnectionInfo info) {
            if (active(h)) h->connection(h->as_callback_handle(), h->local_id,
                {connection_state(info.state), info.kind == ntgcalls::ConnectionInfo::Kind::Presentation ? NTG_CONNECTION_KIND_PRESENTATION : NTG_CONNECTION_KIND_NORMAL}, h->userdata);
        });
        h->call->on_stream_end([h](Stream::Type type, Stream::Device dev) { if (active(h)) h->end(h->as_callback_handle(), h->local_id, static_cast<ntg_stream_type>(type), static_cast<ntg_stream_device>(dev), h->userdata); });
        h->call->on_frames([h](Stream::Mode mode, Stream::Device dev, const std::vector<wrtc::models::Frame>& frames) {
            if (!active(h) || frames.size() > 32) return;
            std::vector<ntg_frame> converted;
            converted.reserve(frames.size());
            for (const auto& frame : frames) {
                converted.push_back({frame.ssrc, const_cast<uint8_t*>(frame.data.data()), frame.data.size(),
                    {frame.frame_data.absolute_capture_timestamp_ms, rotation(frame.frame_data.rotation), frame.frame_data.width, frame.frame_data.height}});
            }
            h->frames(h->as_callback_handle(), h->local_id, static_cast<ntg_stream_mode>(mode), static_cast<ntg_stream_device>(dev), converted.data(), converted.size(), h->userdata);
        });
        auto json = h->call->prepare([h](wrtc::models::ParticipantsRequest req) {
            if (active(h)) h->participants(h->as_callback_handle(), h->local_id, {req.ssrcs.data(), req.ssrcs.size()}, h->userdata);
        });
        if (json.empty() || json.size() > 65536) return -1;
        auto out = std::make_unique<char[]>(json.size() + 1);
        std::memcpy(out.get(), json.c_str(), json.size() + 1);
        *payload = out.release();
        h->prepared = true;
        return 0;
    } catch (...) { return -1; }
}
EXPORT void hadal_e2e_free_payload(char* payload) noexcept { delete[] payload; }
EXPORT int32_t hadal_e2e_connect(Handle* h, const char* response) noexcept {
    if (!active(h) || !h->prepared || h->connected || !response) return -1;
    try { h->call->connect_rtc(response); h->connected = true; return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_stream(Handle* h, ntg_stream_mode mode, ntg_media_description cfg) noexcept {
    if (!active(h) || !h->prepared || (mode != NTG_STREAM_MODE_CAPTURE && mode != NTG_STREAM_MODE_PLAYBACK)) return -1;
    // No screen reader can open here: accept only external I420 frames after
    // presentation RTC setup. No system audio or alternate capture path.
    if (mode == NTG_STREAM_MODE_CAPTURE && (cfg.speaker ||
        (cfg.screen && (!h->presentation_connected || cfg.screen->media_source!=NTG_MEDIA_SOURCE_EXTERNAL)) ||
        (!h->connected && (cfg.microphone || cfg.camera)))) return -1;
    try { h->call->set_stream_sources(static_cast<Stream::Mode>(mode), ntgcalls::media::MediaDescription(audio(cfg.microphone), audio(cfg.speaker), video(cfg.camera), video(cfg.screen))); return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_mute(Handle* h, bool value, bool* result) noexcept {
    if (!active(h) || !h->prepared || !result) return -1;
    try { *result = value ? h->call->mute() : h->call->unmute(); return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_state(Handle* h, ntg_media_state* result) noexcept {
    if (!active(h) || !h->prepared || !result) return -1;
    try { const auto s = h->call->get_state(); *result = {s.muted,s.video_paused,s.video_stopped,s.presentation_paused,s.presentation_stopped}; return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_time(Handle* h, ntg_stream_mode mode, uint64_t* out) noexcept {
    if (!active(h) || !h->prepared || !out) return -1;
    try { *out = h->call->time(static_cast<Stream::Mode>(mode)); return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_video(Handle* h, int64_t user, const char* endpoint, const ntg_ssrc_group* groups, size_t count, uint32_t* out) noexcept {
    if (!active(h) || !h->connected || user <= 0 || !endpoint || !groups || !count || count > 32 || !out) return -1;
    try {
        std::vector<wrtc::models::SsrcGroup> parsed;
        for (size_t i=0;i<count;++i) {
            if (!groups[i].semantics || !groups[i].ssrcs || !groups[i].ssrcs_len || groups[i].ssrcs_len > 32) return -1;
            parsed.push_back({groups[i].semantics, {groups[i].ssrcs, groups[i].ssrcs + groups[i].ssrcs_len}});
        }
        *out = h->call->add_incoming_video(user, endpoint, parsed); return 0;
    } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_remove_video(Handle* h, const char* endpoint, bool* out) noexcept {
    if (!active(h) || !h->connected || !endpoint || !out) return -1;
    try { *out = h->call->remove_incoming_video(endpoint); return 0; } catch (...) { return -1; }
}
EXPORT int32_t hadal_e2e_audio(Handle* h, const ntg_ssrc_mapping* mappings, size_t count) noexcept {
    if (!active(h) || !h->connected || (count && !mappings) || count > 4096) return -1;
    try {
        std::vector<wrtc::models::SsrcMapping> parsed;
        for (size_t i=0;i<count;++i) { if (mappings[i].user_id <= 0 || !mappings[i].ssrc) return -1; parsed.emplace_back(mappings[i].user_id, mappings[i].ssrc); }
        h->call->update_mappings(parsed); return 0;
    } catch (...) { return -1; }
}

EXPORT int32_t hadal_e2e_presentation(Handle* h, char** payload) noexcept {
    if (!active(h) || !h->connected || h->presentation || !payload) return -1;
    *payload=nullptr;
    try {
        auto json=h->call->init_presentation();
        if (json.empty() || json.size()>65536) throw std::runtime_error("Invalid join payload");
        auto out=std::make_unique<char[]>(json.size()+1);
        std::memcpy(out.get(),json.c_str(),json.size()+1);
        *payload=out.release(); h->presentation=true; return 0;
    } catch (...) { try { h->call->stop_presentation(); } catch (...) {} return -1; }
}
EXPORT int32_t hadal_e2e_connect_presentation(Handle* h,const char* response) noexcept {
    if (!active(h)||!h->presentation||h->presentation_connected||!response) return -1;
    try {h->call->connect_presentation(response);h->presentation_connected=true;return 0;} catch (...) {return -1;}
}
EXPORT int32_t hadal_e2e_stop_presentation(Handle* h) noexcept {
    if (!active(h)||!h->presentation) return -1;
    h->presentation_connected=false;h->presentation=false;
    try {h->call->stop_presentation();return 0;} catch (...) {return -1;}
}
EXPORT int32_t hadal_e2e_send_screen_frame(Handle* h,const uint8_t* data,size_t len,ntg_frame_data frame) noexcept {
    if (!active(h)||!h->presentation_connected||!data||frame.width!=1280||frame.height!=720||
        len!=1280u*720u*3u/2u||frame.rotation!=NTG_VIDEO_ROTATION_VIDEO_ROTATION_0) return -1;
    try {
        wrtc::models::FrameData info(frame.absolute_capture_timestamp_ms,webrtc::kVideoRotation_0,frame.width,frame.height);
        // GroupConnection's encoded frame transformer owns encryption; the
        // callback cannot emit an unencrypted frame if TDLib rejects it.
        h->call->send_external_frame(Stream::Device::Screen,bytes::binary(data,data+len),info);
        return 0;
    } catch (...) {return -1;}
}
