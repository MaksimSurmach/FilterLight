import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const sampleRate = 48_000;
const channels = 1;
const bitsPerSample = 16;
const frameBytes = channels * (bitsPerSample / 8);
const headerBytes = 44;
const fullScale = 2 ** (bitsPerSample - 1);
const gapMs = 30;
const notes = [
  { pitchHz: 1175, durationMs: 144, gain: 0.19 },
  { pitchHz: 1567, durationMs: 168, gain: 0.175 },
];

const output = new URL("./default-whistle.wav", import.meta.url);
const argumentsProvided = process.argv.slice(2);
if (argumentsProvided.length > 1 || (argumentsProvided.length === 1 && argumentsProvided[0] !== "--verify")) {
  throw new Error("Usage: node sounds/generate-default-whistle.mjs [--verify]");
}

const expected = synthesizeWhistle();
if (argumentsProvided[0] !== "--verify") {
  writeFileSync(output, expected);
}
const actual = readFileSync(output);
assert(actual.equals(expected), "The bundled WAV differs from the synthesized asset.");
console.log(JSON.stringify(measureWhistle(actual), null, 2));

function frames(milliseconds) {
  return (milliseconds * sampleRate) / 1000;
}

function smoothstep(fraction) {
  const clamped = Math.min(1, Math.max(0, fraction));
  return clamped * clamped * (3 - 2 * clamped);
}

function synthesizeWhistle() {
  const frameCount = frames(notes[0].durationMs + gapMs + notes[1].durationMs);
  const dataBytes = frameCount * frameBytes;
  const wav = Buffer.alloc(headerBytes + dataBytes);

  // Canonical RIFF/WAVE PCM header with one format chunk and one data chunk.
  wav.write("RIFF", 0, "ascii");
  wav.writeUInt32LE(wav.length - 8, 4);
  wav.write("WAVEfmt ", 8, "ascii");
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(channels, 22);
  wav.writeUInt32LE(sampleRate, 24);
  wav.writeUInt32LE(sampleRate * frameBytes, 28);
  wav.writeUInt16LE(frameBytes, 32);
  wav.writeUInt16LE(bitsPerSample, 34);
  wav.write("data", 36, "ascii");
  wav.writeUInt32LE(dataBytes, 40);

  writeNote(wav, 0, notes[0]);
  writeNote(wav, frames(notes[0].durationMs + gapMs), notes[1]);
  return wav;
}

function writeNote(wav, startFrame, { pitchHz, durationMs, gain }) {
  const noteFrames = frames(durationMs);
  let phase = 0;

  for (let frame = 0; frame < noteFrames; frame++) {
    const attack = smoothstep(frame / frames(19));
    const release = smoothstep((noteFrames - 1 - frame) / frames(43));
    const envelope = attack * release;

    // A soft second harmonic and a small pitch rise give each note a whistle tone.
    const wave = 0.97 * Math.sin(phase) + 0.03 * Math.sin(2 * phase);
    const pcm = Math.round(envelope * gain * wave * (fullScale - 1));
    wav.writeInt16LE(pcm, headerBytes + (startFrame + frame) * frameBytes);

    const pitchScoopHz = 60 * (1 - smoothstep(frame / frames(22)));
    phase += (2 * Math.PI * (pitchHz - pitchScoopHz)) / sampleRate;
  }
}

function measureWhistle(wav) {
  assert.equal(wav.toString("ascii", 0, 4), "RIFF");
  assert.equal(wav.readUInt32LE(4), wav.length - 8);
  assert.equal(wav.toString("ascii", 8, 16), "WAVEfmt ");
  assert.equal(wav.readUInt32LE(16), 16);
  assert.equal(wav.readUInt16LE(20), 1);
  assert.equal(wav.readUInt16LE(22), channels);
  assert.equal(wav.readUInt32LE(24), sampleRate);
  assert.equal(wav.readUInt32LE(28), sampleRate * frameBytes);
  assert.equal(wav.readUInt16LE(32), frameBytes);
  assert.equal(wav.readUInt16LE(34), bitsPerSample);
  assert.equal(wav.toString("ascii", 36, 40), "data");

  const dataBytes = wav.readUInt32LE(40);
  assert.equal(dataBytes, wav.length - headerBytes);
  assert.equal(dataBytes % frameBytes, 0);
  const frameCount = dataBytes / frameBytes;
  const durationMs = (1000 * frameCount) / sampleRate;
  assert.equal(durationMs, notes[0].durationMs + gapMs + notes[1].durationMs);

  const samples = Array.from({ length: frameCount }, (_, frame) =>
    wav.readInt16LE(headerBytes + frame * frameBytes),
  );
  const firstEnd = frames(notes[0].durationMs);
  const secondStart = firstEnd + frames(gapMs);
  for (const boundary of [0, firstEnd - 1, secondStart, frameCount - 1]) {
    assert.equal(samples[boundary], 0, "Each note starts and ends at zero.");
  }
  assert(samples.slice(firstEnd, secondStart).every((sample) => sample === 0));

  const peak = samples.reduce((maximum, sample) => Math.max(maximum, Math.abs(sample)), 0);
  const sumSquares = samples.reduce((sum, sample) => sum + sample ** 2, 0);
  assert(peak > 0 && peak <= 0.2 * fullScale, "The asset stays below 20% of PCM peak amplitude.");

  const notePitchesHz = [pitchAt(samples, 0), pitchAt(samples, secondStart)];
  for (const [index, measured] of notePitchesHz.entries()) {
    assert(Math.abs(measured - notes[index].pitchHz) < 1, "The measured note pitch matches its target.");
  }

  return {
    encoding: "PCM signed 16-bit little-endian",
    channels,
    sampleRateHz: sampleRate,
    frames: frameCount,
    durationMs,
    sizeBytes: wav.length,
    peakSample: peak,
    peakDbfs: Number((20 * Math.log10(peak / fullScale)).toFixed(2)),
    rmsDbfs: Number((20 * Math.log10(Math.sqrt(sumSquares / frameCount) / fullScale)).toFixed(2)),
    notePitchesHz: notePitchesHz.map((pitch) => Number(pitch.toFixed(2))),
    sha256: createHash("sha256").update(wav).digest("hex"),
  };
}

function pitchAt(samples, noteStart) {
  const crossings = [];
  // Measure the stable part of the note, after the pitch scoop and before release.
  for (let frame = noteStart + frames(40); frame < noteStart + frames(95); frame++) {
    const previous = samples[frame - 1];
    const current = samples[frame];
    if (previous <= 0 && current > 0) {
      crossings.push(frame - current / (current - previous));
    }
  }
  assert(crossings.length >= 2, "The note contains measurable waveform cycles.");
  return ((crossings.length - 1) * sampleRate) / (crossings.at(-1) - crossings[0]);
}
