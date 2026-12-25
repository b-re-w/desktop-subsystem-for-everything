// A Metal library comes from an app, so its translator has to refuse a damaged one, whatever is wrong
// with it, and read nothing outside it. This damages a good library in every way its container can be:
// cut short at every length, and with every number of it replaced by values around and far beyond the
// file's end. Built with AddressSanitizer where there is one, a read outside the file ends the test.
//
//   damaged <good.metallib>            every damaged container
//   damaged <library> refused          one library that must be refused
//   damaged <good.metallib> bits <n>   one bit of the bitcode changed, the n-th of a fixed series

#include <iridium/iridium.hpp>

#include <algorithm>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <memory>
#include <string>
#include <vector>

using Bytes = std::vector<uint8_t>;

static bool translates(const Bytes& library) {
    // exactly as long as the file, so that the first byte after it is not ours
    std::unique_ptr<uint8_t[]> exact(new uint8_t[library.size()]);
    std::copy(library.begin(), library.end(), exact.get());
    size_t size = 0;
    Iridium::OutputInfo info;
    void* spirv = Iridium::translate(exact.get(), library.size(), size, info);
    std::free(spirv);
    return spirv != nullptr;
}

static uint64_t get(const Bytes& bytes, size_t at, size_t width) {
    uint64_t value = 0;
    for (size_t i = 0; i < width; ++i) {
        value |= static_cast<uint64_t>(bytes[at + i]) << (8 * i);
    }
    return value;
}

static void set(Bytes& bytes, size_t at, size_t width, uint64_t value) {
    for (size_t i = 0; i < width; ++i) {
        bytes[at + i] = static_cast<uint8_t>(value >> (8 * i));
    }
}

struct Number {
    std::string name;
    size_t at;
    size_t width;
    // what the number is added to before it is compared with the file's end; nothing may reach beyond it
    uint64_t from;
};

// The numbers of the container, found by walking it.
static std::vector<Number> numbersOf(const Bytes& good) {
    std::vector<Number> numbers;
    const char* sections[] = { "function list", "public metadata", "private metadata", "bitcode" };
    for (size_t i = 0; i < 4; ++i) {
        size_t at = 24 + 16 * i;
        numbers.push_back({ std::string(sections[i]) + " offset", at, 8, 0 });
        numbers.push_back({ std::string(sections[i]) + " size", at + 8, 8, get(good, at, 8) });
    }
    size_t at = get(good, 24, 8);
    const uint64_t bitcode = get(good, 72, 8);
    const auto count = get(good, at, 4);
    numbers.push_back({ "function count", at, 4, UINT64_MAX });
    at += 4;
    for (uint64_t i = 0; i < count; ++i) {
        const auto name = "function " + std::to_string(i) + " ";
        const size_t end = at + get(good, at, 4);
        numbers.push_back({ name + "description size", at, 4, UINT64_MAX });
        at += 4;
        size_t sizeAt = 0;
        uint64_t offset = 0;
        while (std::memcmp(&good[at], "ENDT", 4) != 0) {
            const std::string tag(good.begin() + at, good.begin() + at + 4);
            const auto size = get(good, at + 4, 2);
            numbers.push_back({ name + tag + " size", at + 4, 2, UINT64_MAX });
            if (tag == "MDSZ") {
                sizeAt = at + 6;
            } else if (tag == "OFFT") {
                offset = get(good, at + 22, 8);
                numbers.push_back({ name + "bitcode offset", at + 22, 8, bitcode });
            }
            at += 6 + size;
        }
        numbers.push_back({ name + "bitcode size", sizeAt, 8, bitcode + offset });
        at = end;
    }
    return numbers;
}

static int damageContainer(const Bytes& good) {
    if (!translates(good)) {
        fprintf(stderr, "the undamaged library is refused\n");
        return 1;
    }
    size_t failures = 0;
    size_t tried = 0;

    for (size_t length = 0; length < good.size(); ++length) {
        ++tried;
        if (translates(Bytes(good.begin(), good.begin() + length))) {
            fprintf(stderr, "a library cut to %zu of %zu bytes is translated\n", length, good.size());
            ++failures;
        }
    }

    const uint64_t size = good.size();
    for (const auto& number: numbersOf(good)) {
        const uint64_t limit = number.width == 8 ? UINT64_MAX : (1ull << (8 * number.width)) - 1;
        const uint64_t real = get(good, number.at, number.width);
        std::vector<uint64_t> values { 0, 1, 2, 3, 4, 5, 15, 16, 19, 20, 21, real - 1, real + 1, size - 1, size, size + 1, size * 2,
            0x7fff, 0xffff, 0x7fffffff, 0x80000000, 0xffffffff, 0x7fffffffffffffff, 0x8000000000000000, UINT64_MAX - 1, UINT64_MAX };
        // sums that wrap around to somewhere inside the file
        for (uint64_t inside: { uint64_t(0), uint64_t(1), uint64_t(88), size / 2, size }) {
            values.push_back(inside - number.from);
            values.push_back(inside - real);
        }
        for (uint64_t value: values) {
            value &= limit;
            if (value == real) {
                continue;
            }
            auto damaged = good;
            set(damaged, number.at, number.width, value);
            ++tried;
            const bool translated = translates(damaged);
            const bool outside = number.from != UINT64_MAX && (value > size || number.from > size - value);
            if (translated && outside) {
                fprintf(stderr, "a library whose %s is %llu is translated\n", number.name.c_str(), static_cast<unsigned long long>(value));
                ++failures;
            }
        }
    }

    // the wrapper that Apple's compiler puts around bitcode has an offset and a size of its own
    const size_t bitcode = get(good, 72, 8);
    for (uint32_t offset: { 0u, 20u, 0x7fffffffu, 0xffffffffu }) {
        for (uint32_t length: { 0u, 1u, 64u, 0x80000000u, 0xffffffffu }) {
            auto damaged = good;
            set(damaged, bitcode, 4, 0x0b17c0de);
            set(damaged, bitcode + 8, 4, offset);
            set(damaged, bitcode + 12, 4, length);
            ++tried;
            if (translates(damaged)) {
                fprintf(stderr, "bitcode in a wrapper with offset %u and size %u is translated\n", offset, length);
                ++failures;
            }
        }
    }

    printf("%zu damaged libraries, %zu wrongly translated\n", tried, failures);
    return failures == 0 ? 0 : 1;
}

int main(int argc, char** argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: damaged <library> [refused | bits <n>]\n");
        return 2;
    }
    std::ifstream file(argv[1], std::ios::binary);
    Bytes library((std::istreambuf_iterator<char>(file)), std::istreambuf_iterator<char>());
    if (library.size() < 88 || !Iridium::init()) {
        fprintf(stderr, "cannot read %s or load LLVM\n", argv[1]);
        return 2;
    }

    const std::string mode = argc > 2 ? argv[2] : "";
    if (mode == "refused") {
        if (translates(library)) {
            fprintf(stderr, "%s is translated\n", argv[1]);
            return 1;
        }
        return 0;
    }
    if (mode == "bits" && argc > 3) {
        // splitmix64, so that a number names the same bit everywhere
        uint64_t state = std::strtoull(argv[3], nullptr, 10) * 0x9e3779b97f4a7c15ull;
        state = (state ^ (state >> 30)) * 0xbf58476d1ce4e5b9ull;
        state = (state ^ (state >> 27)) * 0x94d049bb133111ebull;
        state ^= state >> 31;
        const uint64_t start = get(library, 72, 8);
        const uint64_t bit = state % ((library.size() - start) * 8);
        library[start + bit / 8] ^= static_cast<uint8_t>(1u << (bit % 8));
        return translates(library) ? 0 : 1;
    }
    return damageContainer(library);
}
