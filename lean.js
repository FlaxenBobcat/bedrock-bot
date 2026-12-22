// The protocol library takes 500 KB for every packet it unpacks and 268 KB for every one it packs, however small. That made each
// bot clean up all its memory twice a second (up to 32 ms at a time, late ticks). Here both take what the packet needs.
const { createHash } = require('crypto')
const zlib = require('zlib')
const { ProtoDefCompiler } = require('protodef').Compiler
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

// Squeezing a tiny packet costs more than it saves, so small ones go out as they are. The library marks each packet either way.
const encode = Framer.prototype.encode
Framer.prototype.encode = function () {
  if (this.writeCompressor) this.compressionThreshold = Math.max(this.compressionThreshold, 512)
  return encode.call(this)
}

// Bots in one process (group.js) are sent the same recipes, items and so on when they join. Reading those takes a tenth of a second,
// in which no other bot can move, and megabytes. So a big packet that was read before gives the same answer again.
const BIG = 16384
const KEEP = 16
function readOnce (code) {
  const read = code.parsePacketBuffer
  const answers = new Map() // hash -> what it says, oldest first
  code.parsePacketBuffer = function (type, buffer, offset = 0) {
    if (buffer.length < BIG || offset) return read.call(this, type, buffer, offset)
    const key = type + createHash('sha1').update(buffer).digest('base64')
    if (answers.has(key)) return { data: answers.get(key), metadata: { size: buffer.length }, buffer, fullBuffer: buffer }
    const answer = read.call(this, type, buffer, offset)
    // Pieces of the map come by the hundred, and world.js sees to those.
    if (answer.metadata.size === buffer.length && !/chunk/.test(answer.data.name)) {
      answers.set(key, answer.data)
      if (answers.size > KEEP) answers.delete(answers.keys().next().value)
    }
    return answer
  }
  return code
}

// The library also builds the code that reads and writes packets twice for every connection. Once for each version is enough.
const built = new WeakMap() // the version's description of a packet -> the code
const build = ProtoDefCompiler.prototype.compileProtoDefSync
ProtoDefCompiler.prototype.compileProtoDefSync = function (...args) {
  const packet = this.readCompiler.types.mcpe_packet
  if (!packet) return build.apply(this, args)
  if (!built.has(packet)) built.set(packet, readOnce(build.apply(this, args)))
  return built.get(packet)
}
