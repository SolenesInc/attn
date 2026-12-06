import { hkdf } from '@noble/hashes/hkdf.js'
import { hmac } from '@noble/hashes/hmac.js'
import { sha256 } from '@noble/hashes/sha2.js'
import { ml_kem768 } from '@noble/post-quantum/ml-kem.js'
import { toBase64Url } from './bytes'

export type NoiseCrypto = {
  readonly x25519PublicKey: (privateKey: Uint8Array) => Promise<Uint8Array>
  readonly x25519SharedSecret: (privateKey: Uint8Array, publicKey: Uint8Array) => Promise<Uint8Array>
  readonly seal: (
    key: Uint8Array,
    nonce: Uint8Array,
    ad: Uint8Array,
    plaintext: Uint8Array,
  ) => Promise<Uint8Array>
  readonly open: (
    key: Uint8Array,
    nonce: Uint8Array,
    ad: Uint8Array,
    sealed: Uint8Array,
  ) => Promise<Uint8Array>
}

export const HandshakeKind = { paired: 3, pair: 4 } as const
export type HandshakeKind = (typeof HandshakeKind)[keyof typeof HandshakeKind]

const encoder = new TextEncoder()
const empty = new Uint8Array(0)

export const prologue = (phoneSignPub: Uint8Array): Uint8Array =>
  concat(encoder.encode('attn-cloud/v1 noise\n'), phoneSignPub)

export const concat = (...parts: ReadonlyArray<Uint8Array>): Uint8Array => {
  const out = new Uint8Array(parts.reduce((size, part) => size + part.length, 0))
  let offset = 0
  for (const part of parts) {
    out.set(part, offset)
    offset += part.length
  }
  return out
}

const nonceBytes = (n: bigint): Uint8Array => {
  const nonce = new Uint8Array(12)
  new DataView(nonce.buffer).setBigUint64(4, n, true)
  return nonce
}

export class CipherState {
  private n = 0n
  constructor(
    private readonly crypto: NoiseCrypto,
    private readonly key: Uint8Array,
  ) {}

  encrypt(plaintext: Uint8Array, ad: Uint8Array = empty): Promise<Uint8Array> {
    return this.crypto.seal(this.key, nonceBytes(this.n++), ad, plaintext)
  }

  decrypt(ciphertext: Uint8Array, ad: Uint8Array = empty): Promise<Uint8Array> {
    return this.crypto.open(this.key, nonceBytes(this.n++), ad, ciphertext)
  }
}

const noiseHkdf = (chainingKey: Uint8Array, ikm: Uint8Array, outputs: 2 | 3): Array<Uint8Array> => {
  const tempKey = hmac(sha256, chainingKey, ikm)
  const out1 = hmac(sha256, tempKey, Uint8Array.of(1))
  const out2 = hmac(sha256, tempKey, concat(out1, Uint8Array.of(2)))
  if (outputs === 2) return [out1, out2]
  return [out1, out2, hmac(sha256, tempKey, concat(out2, Uint8Array.of(3)))]
}

class SymmetricState {
  private h: Uint8Array
  private ck: Uint8Array
  private cipher: CipherState | undefined

  constructor(
    private readonly crypto: NoiseCrypto,
    protocolName: string,
  ) {
    const name = encoder.encode(protocolName)
    this.h = name.length <= 32 ? concat(name, new Uint8Array(32 - name.length)) : sha256(name)
    this.ck = this.h
  }

  mixHash(data: Uint8Array): void {
    this.h = sha256(concat(this.h, data))
  }

  mixKey(ikm: Uint8Array): void {
    const [ck, key] = noiseHkdf(this.ck, ikm, 2)
    this.ck = ck!
    this.cipher = new CipherState(this.crypto, key!)
  }

  mixKeyAndHash(ikm: Uint8Array): void {
    const [ck, tempH, key] = noiseHkdf(this.ck, ikm, 3)
    this.ck = ck!
    this.mixHash(tempH!)
    this.cipher = new CipherState(this.crypto, key!)
  }

  async encryptAndHash(plaintext: Uint8Array): Promise<Uint8Array> {
    const out = this.cipher ? await this.cipher.encrypt(plaintext, this.h) : plaintext
    this.mixHash(out)
    return out
  }

  async decryptAndHash(ciphertext: Uint8Array): Promise<Uint8Array> {
    const out = this.cipher ? await this.cipher.decrypt(ciphertext, this.h) : ciphertext
    this.mixHash(ciphertext)
    return out
  }

  split(): { send: CipherState; recv: CipherState } {
    const [k1, k2] = noiseHkdf(this.ck, empty, 2)
    return { send: new CipherState(this.crypto, k1!), recv: new CipherState(this.crypto, k2!) }
  }
}

export type Transport = { send: CipherState; recv: CipherState }

export type InitiatorConfig = {
  kind: HandshakeKind
  staticPrivate: Uint8Array
  homeStaticPublic: Uint8Array
  phoneSignPub: Uint8Array
  qrSecret?: Uint8Array
  ephemeralPrivate?: Uint8Array
  mlkemSeed?: Uint8Array
}

const dhLen = 32
const tagLen = 16
const mlkemCiphertextLen = 1088
const pskInfo = encoder.encode('attn-cloud/v1 noise psk')

export const startHandshake = async (
  noiseCrypto: NoiseCrypto,
  config: InitiatorConfig,
  claim: Readonly<Record<string, string>>,
) => {
  if (config.kind === HandshakeKind.pair && config.qrSecret?.length !== 32) {
    throw new Error(
      `pairing needs a 32-byte secret from the QR code; got ${config.qrSecret?.length ?? 0} bytes`,
    )
  }
  const mlkem = ml_kem768.keygen(config.mlkemSeed)
  const payload = encoder.encode(JSON.stringify({ ...claim, mlkem_ek: toBase64Url(mlkem.publicKey) }))
  const state = new SymmetricState(noiseCrypto, 'Noise_IKpsk2_25519_ChaChaPoly_SHA256')
  state.mixHash(prologue(config.phoneSignPub))
  state.mixHash(config.homeStaticPublic)

  const ephemeralPrivate = config.ephemeralPrivate ?? crypto.getRandomValues(new Uint8Array(32))
  const ephemeralPublic = await noiseCrypto.x25519PublicKey(ephemeralPrivate)
  state.mixHash(ephemeralPublic)
  state.mixKey(ephemeralPublic)
  state.mixKey(await noiseCrypto.x25519SharedSecret(ephemeralPrivate, config.homeStaticPublic))
  const sealedStatic = await state.encryptAndHash(await noiseCrypto.x25519PublicKey(config.staticPrivate))
  state.mixKey(await noiseCrypto.x25519SharedSecret(config.staticPrivate, config.homeStaticPublic))
  const sealedPayload = await state.encryptAndHash(payload)
  const firstFrame = concat(Uint8Array.of(config.kind), ephemeralPublic, sealedStatic, sealedPayload)

  const finish = async (reply: Uint8Array): Promise<Transport> => {
    if (reply.length < mlkemCiphertextLen + dhLen + tagLen) {
      throw new Error(
        `the home's handshake reply is ${reply.length} bytes; an ML-KEM-768 ciphertext and a Noise reply are at least ${mlkemCiphertextLen + dhLen + tagLen}`,
      )
    }
    const sharedKey = ml_kem768.decapsulate(reply.subarray(0, mlkemCiphertextLen), mlkem.secretKey)
    const psk = hkdf(sha256, concat(sharedKey, config.qrSecret ?? empty), undefined, pskInfo, 32)
    const msg2 = reply.subarray(mlkemCiphertextLen)
    const homeEphemeral = msg2.subarray(0, dhLen)
    state.mixHash(homeEphemeral)
    state.mixKey(homeEphemeral)
    state.mixKey(await noiseCrypto.x25519SharedSecret(ephemeralPrivate, homeEphemeral))
    state.mixKey(await noiseCrypto.x25519SharedSecret(config.staticPrivate, homeEphemeral))
    state.mixKeyAndHash(psk)
    await state.decryptAndHash(msg2.subarray(dhLen))
    return state.split()
  }

  return { firstFrame, finish }
}
