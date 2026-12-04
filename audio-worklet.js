const destinationRate = 16000;
const frameLength = destinationRate / 10;

class RecapPcm extends AudioWorkletProcessor {
  constructor() {
    super();
    this.rate = sampleRate;
    this.reset();
    this.active = true;
    this.port.onmessage = ({ data }) => {
      if (data === "flush") {
        this.flush();
        this.port.postMessage("flushed");
      } else if (data === "pause") {
        this.flush();
        this.active = false;
      } else if (data === "resume") {
        this.reset();
        this.active = true;
      }
    };
  }

  reset() {
    this.frame = new ArrayBuffer(frameLength * 2);
    this.view = new DataView(this.frame);
    this.cursor = 0;
    this.phase = 0;
    this.sum = 0;
    this.weight = 0;
  }

  flush() {
    if (this.cursor > 0) {
      const ready = this.cursor === frameLength ? this.frame : this.frame.slice(0, this.cursor * 2);
      this.port.postMessage(ready, [ready]);
    }
    this.reset();
  }

  write(sample) {
    const bounded = Math.max(-1, Math.min(1, sample));
    this.view.setInt16(this.cursor * 2, Math.round(bounded * (bounded < 0 ? 32768 : 32767)), true);
    this.cursor += 1;
    if (this.cursor === frameLength) {
      const ready = this.frame;
      this.port.postMessage(ready, [ready]);
      this.frame = new ArrayBuffer(frameLength * 2);
      this.view = new DataView(this.frame);
      this.cursor = 0;
    }
  }

  process(inputs) {
    const channels = inputs[0];
    if (!this.active || !channels?.length) return true;
    for (let index = 0; index < channels[0].length; index++) {
      let sample = 0;
      for (const channel of channels) sample += channel[index] / channels.length;
      let remaining = destinationRate;
      while (remaining > 0) {
        const portion = Math.min(remaining, this.rate - this.phase);
        this.sum += sample * portion;
        this.weight += portion;
        this.phase += portion;
        remaining -= portion;
        if (this.phase === this.rate) {
          this.write(this.sum / this.weight);
          this.phase = 0;
          this.sum = 0;
          this.weight = 0;
        }
      }
    }
    return true;
  }
}

registerProcessor("recap-pcm", RecapPcm);
