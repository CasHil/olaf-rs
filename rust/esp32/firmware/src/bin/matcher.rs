// olaf-rs: a Rust port of Olaf, Overly Lightweight Acoustic Fingerprinting
// Olaf: Copyright (C) 2019-2025  Joren Six
// Rust port: Copyright (C) 2026  the olaf-rs contributors
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU Affero General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU Affero General Public License for more details.
//
// You should have received a copy of the GNU Affero General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.

//! Olaf on an ESP32 with an INMP441 I2S microphone: the Rust port of
//! `targets/ESP32/esp32_inmp441_olaf/esp32_inmp441_olaf.ino`.
//!
//! Samples from the microphone are amplified, converted to floats and
//! matched against the reference compiled into the firmware (see
//! `rust/olaf/build.rs` and `OLAF_FP_REF_MEM`). Results are printed on the
//! serial port every second, in the sketch's format. While a match with at
//! least five aligned fingerprints is found, the LED blinks quickly; it
//! stops when the matcher reports no match.
//!
//! The audio path is `olaf::listener::Listener`, which
//! `rust/bench/esp32_check.sh` compares with the sketch's C code.
//!
//! Wiring (ESP32): INMP441 WS to GPIO25, SD to GPIO33, SCK to GPIO32, L/R to
//! ground (left channel). LED on GPIO2. The sketch uses `LED_BUILTIN 11`, but
//! GPIO11 is wired to the SPI flash on ESP32 modules, so this port uses the
//! LED pin of common development boards. ESP32-C3: WS GPIO4, SD GPIO5,
//! SCK GPIO6, LED GPIO8.

#![no_std]
#![no_main]

extern crate alloc;

use esp_backtrace as _;
use esp_hal::delay::Delay;
use esp_hal::dma_rx_stream_buffer;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::i2s::master::{Channels, DataFormat, I2s, TdmConfig};
use esp_hal::main;
use esp_hal::time::{Duration, Instant, Rate};
use esp_println::{print, println};

use olaf::config::Config;
use olaf::listener::{i16_sample, Listener};
use olaf::matcher::Match;
#[cfg(not(feature = "packed"))]
use olaf::mem::{reference, MemDb};
#[cfg(feature = "packed")]
use olaf::packed::PackedDb;

esp_bootloader_esp_idf::esp_app_desc!();

/// A packed index of many recordings (`olaf_pack store`), in flash.
#[cfg(feature = "packed")]
static INDEX: &[u8] = include_bytes!(env!("OLAF_FP_REF_PACK"));

/// Amplifies the quiet microphone signal, as the sketch's `gain_factor`.
const GAIN: u16 = 40;

/// Bytes per microphone read (the sketch's `bufferLen`).
const READ_BYTES: usize = 64;

/// Whether the LED should blink: set by the result callback, read by the
/// main loop (the sketch starts and suspends a FreeRTOS blink task).
static BLINK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

/// The sketch's `olaf_fp_matcher_callback_esp32`.
fn on_result(m: &Match<'_>) {
    print!("{}, {:.2}, {:.2}, ", m.match_count, m.query_start, m.query_stop);
    for chunk in m.path.utf8_chunks() {
        print!("{}", chunk.valid());
    }
    println!(", {}, {:.2}, {:.2}", m.match_identifier, m.reference_start, m.reference_stop);
    use core::sync::atomic::Ordering;
    if m.match_count >= 5 {
        BLINK.store(true, Ordering::Relaxed);
    }
    if m.match_count == 0 {
        BLINK.store(false, Ordering::Relaxed);
    }
}

/// The C code prints diagnostics to `stderr`, which the sketch points at
/// the serial port.
fn diag(args: core::fmt::Arguments<'_>) {
    print!("{args}");
}

#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(esp_hal::clock::CpuClock::max()));
    esp_alloc::heap_allocator!(size: 128 * 1024);
    // A library's matcher holds more candidates: up to about 140 KB for 12
    // hours of music (rust/bench/embedded). Add the 64 KB the bootloader
    // leaves behind.
    #[cfg(feature = "packed")]
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 64 * 1024);
    olaf::diag::set_sink(diag);
    let delay = Delay::new();

    #[cfg(feature = "esp32")]
    let (led, dma, sck, ws, sd) = (
        peripherals.GPIO2,
        peripherals.DMA_I2S0,
        peripherals.GPIO32,
        peripherals.GPIO25,
        peripherals.GPIO33,
    );
    #[cfg(feature = "esp32c3")]
    let (led, dma, sck, ws, sd) = (
        peripherals.GPIO8,
        peripherals.DMA_CH0,
        peripherals.GPIO6,
        peripherals.GPIO4,
        peripherals.GPIO5,
    );
    let mut led = Output::new(led, Level::Low, OutputConfig::default());

    println!("[OLAF] Free memory before init: {} bytes", esp_alloc::HEAP.free());
    // Leaked: the listener borrows the settings for the life of the program.
    #[cfg(not(feature = "packed"))]
    let (config, db) = (Config::esp_32(), MemDb::new(reference()));
    // The index says which settings made its fingerprints.
    #[cfg(feature = "packed")]
    let (config, db) = match PackedDb::new(INDEX) {
        Ok(db) => {
            println!("[OLAF] Packed index: {} recordings, {} fingerprints, {} bytes", db.recordings(), db.len(), db.size());
            (db.settings().config(), db)
        }
        Err(e) => {
            println!("OLAF index invalid ({e:?}); audio processing disabled");
            loop {
                delay.delay_millis(1000);
            }
        }
    };
    let config: &'static Config = alloc::boxed::Box::leak(alloc::boxed::Box::new(config));
    let Some(mut listener) = Listener::new(config, db, on_result) else {
        println!("OLAF initialization failed; audio processing disabled");
        loop {
            delay.delay_millis(1000);
        }
    };
    println!("[OLAF] Free after init: {} bytes", esp_alloc::HEAP.free());

    for _ in 0..10 {
        led.set_high();
        delay.delay_millis(100);
        led.set_low();
        delay.delay_millis(120);
    }

    // 16-bit samples, left channel only, 16 kHz, Philips standard.
    let i2s = I2s::new(
        peripherals.I2S0,
        dma,
        TdmConfig::new_tdm_philips()
            .with_sample_rate(Rate::from_hz(16_000))
            .with_data_format(DataFormat::Data16Channel16)
            .with_channels(Channels::LEFT),
    )
    .expect("I2S configuration");
    let rx = i2s
        .i2s_rx
        .with_bclk(sck)
        .with_ws(ws)
        .with_din(sd)
        .build();
    let mut transfer = rx.read(dma_rx_stream_buffer!(8 * READ_BYTES * 8, 512)).expect("I2S read");

    let mut bytes = [0u8; READ_BYTES];
    let mut samples = [0f32; READ_BYTES / 2];
    let mut next_toggle = Instant::now();
    loop {
        if BLINK.load(core::sync::atomic::Ordering::Relaxed) && Instant::now() >= next_toggle {
            led.toggle();
            next_toggle = Instant::now() + Duration::from_millis(80);
        }
        if listener.failed() {
            continue;
        }
        let available = transfer.available_bytes().min(READ_BYTES) & !1;
        if available == 0 {
            continue;
        }
        transfer.pop(&mut bytes[..available]);
        let n = available / 2;
        for (s, b) in samples[..n].iter_mut().zip(bytes.chunks_exact(2)) {
            *s = i16_sample(i16::from_le_bytes([b[0], b[1]]), GAIN);
        }
        listener.push(&samples[..n]);
    }
}
