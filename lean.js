// The protocol library takes 500 KB for every packet it unpacks and 268 KB for every one it packs, however small. That made each
// bot clean up all its memory twice a second (up to 32 ms at a time, late ticks). Here both take what the packet needs.
const zlib = require('zlib')
const { Framer } = require('bedrock-protocol/src/transforms/framer')

const unpack = Framer.decompress
Framer.decompress = function (algorithm, buffer) {
  if (algorithm !== 0 && algorithm !== 'deflate') return unpack.call(this, algorithm, buffer)
  return zlib.inflateRawSync(buffer, { chunkSize: Math.min(512000, Math.max(1024, buffer.length * 6)) })
}

const pack = Framer.prototype.compress
Framer.prototype.compress = function (buffer) {
  if (this.compressor !== 'deflate' || buffer.length > 4096) return pack.call(this, buffer)
  return zlib.deflateRawSync(buffer, { level: this.compressionLevel, windowBits: 12, memLevel: 5, chunkSize: Math.max(1024, buffer.length + 64) })
}
