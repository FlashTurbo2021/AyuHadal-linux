// SPDX-License-Identifier: LGPL-3.0-only
#pragma once
#include <array>
#include <algorithm>
#include <atomic>
#include <cstddef>
#include <cstdint>
#include <wrtc/interfaces/media/e2e_encryptor.hpp>
namespace hadal_e2e {
// Return result bytes exactly once. sender == 0: encrypt; sender > 0: decrypt.
using Crypt = int32_t(*)(void*, int64_t, uint32_t, const uint8_t*, size_t, uint8_t*, size_t, size_t*);
class Bridge final : public wrtc::interfaces::media::E2EEncryptor {
    Crypt fn_; void* user_; std::atomic<bool> enabled_{true};
    static constexpr size_t limit = 4 * 1024 * 1024;
    bytes::binary process(int64_t sender, const bytes::binary& data, size_t prefix) noexcept {
        try {
            if (!enabled_.load(std::memory_order_acquire) || !fn_ || data.empty() || data.size() > limit || prefix > data.size() || sender < 0) return {};
            bytes::binary result(data.size() + (sender == 0 ? 4096 : 0));
            size_t len = 0;
            auto status = fn_(user_, sender, static_cast<uint32_t>(prefix), data.data(), data.size(), result.data(), result.size(), &len);
            if (status != 0 || !enabled_.load(std::memory_order_acquire) || len == 0 || len > result.size() ||
                (sender == 0 && (len <= data.size() || !std::equal(data.begin(), data.begin() + prefix, result.begin()))) ||
                (sender != 0 && len >= data.size())) {
                for (auto& b : result) *reinterpret_cast<volatile uint8_t*>(&b) = 0;
                return {};
            }
            result.resize(len);
            return result;
        } catch (...) { return {}; }
    }
public:
    Bridge(Crypt fn, void* user) : fn_(fn), user_(user) {}
    bytes::binary encrypt(const bytes::binary& data, size_t prefix) override { return process(0, data, prefix); }
    bytes::binary decrypt(int64_t sender, const bytes::binary& data) override { return sender > 0 ? process(sender, data, 0) : bytes::binary{}; }
    void revoke() noexcept { enabled_.store(false, std::memory_order_release); }
};

} // namespace hadal_e2e
