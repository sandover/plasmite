/*
Purpose: Stable TypeScript declarations for the public Node bindings API.
Key Exports: Client, Pool, Message, Reader, and remote client types.
Role: Preserve complete JS + native type surface independently of generated files.
Invariants: Public runtime exports from index.js are represented here.
Invariants: Numeric sequence fields accept number or bigint input.
Notes: Canonical declaration source for package typing (`package.json#types`).
*/

export const Durability: {
  readonly Fast: 0
  readonly Flush: 1
}
export type Durability = typeof Durability[keyof typeof Durability]

export const ErrorKind: {
  readonly Internal: 1
  readonly Usage: 2
  readonly NotFound: 3
  readonly AlreadyExists: 4
  readonly Busy: 5
  readonly Permission: 6
  readonly Corrupt: 7
  readonly Io: 8
  readonly RetentionGap: 9
}
export type ErrorKind = typeof ErrorKind[keyof typeof ErrorKind]
export const DEFAULT_POOL_DIR: string | undefined
export const DEFAULT_POOL_SIZE_BYTES: number

export interface MessageMeta {
  readonly tags: readonly string[]
  readonly sender?: string
  readonly source?: string
}

export class Message<T = unknown> {
  private constructor()
  readonly seq: bigint
  readonly time: bigint
  readonly data: T
  readonly meta: MessageMeta
  readonly json: string
  toString(): string
  /** Copy of the message in the Lite3 binary encoding. */
  toBinary(): Buffer
  field<K extends keyof T & string>(name: K): T[K] | undefined
  field(name: string): unknown
}

export class PlasmiteError extends Error {
  kind?: ErrorKind
  status?: number
  hint?: string
  path?: string
  seq?: bigint
  offset?: bigint
  missing?: bigint
  nextSeq?: bigint
  cause?: unknown
}

export interface OpenPoolOptions {
  create?: boolean
  token?: string
  /** Default source for new messages on local and HTTP pools. */
  source?: string
}
export interface PoolDescription {
  about?: string
  example?: Record<string, unknown>
}
export interface CreatePoolOptions extends PoolDescription {
  sizeBytes?: number | bigint
}
export interface PoolInfo extends PoolDescription {
  name: string
  path: string
  fileSize: bigint
  bounds: { oldest?: bigint; newest?: bigint }
}
export interface ReadOptions {
  since?: number | bigint | string | Instant
  last?: number | bigint
  tags?: readonly string[]
  signal?: AbortSignal
}
export interface FeedOptions { tags?: readonly string[]; durability?: Durability | "fast" | "flush" }
type ForwardOptions<Options> = Omit<Options, "tags">
type BytesOptions<Options> = (Options & { format: "json" }) | (ForwardOptions<Options> & { format: "binary" })
declare const instantType: unique symbol
export interface Instant { readonly [instantType]: true }
export function at(time: number | bigint): Instant
export function createPool(poolRef: string, options?: number | bigint | CreatePoolOptions): Pool
type OpenedPool<Ref extends string> = string extends Ref ? Pool | RemotePool | UdpPool
  : Lowercase<Ref> extends `udp://${string}` ? UdpPool
  : Lowercase<Ref> extends `http://${string}` | `https://${string}` ? Pool | RemotePool
  : Pool
export function openPool<Ref extends string>(poolRef: Ref, options?: OpenPoolOptions): Promise<OpenedPool<Ref>>
export function listPools(): PoolInfo[]
export function deletePool(poolRef: string): void

export interface Reader<T = Message> extends AsyncIterableIterator<T> {
  next(): Promise<IteratorResult<T, undefined>>
  read(options?: { timeoutMs?: number }): Promise<T | null>
  return(): Promise<IteratorResult<T, undefined>>
  [Symbol.asyncDispose](): Promise<void>
  close(): void
}

export class Client {
  constructor(poolDir?: string)
  createPool(poolRef: string, options?: number | bigint | CreatePoolOptions): Pool
  openPool<Ref extends string>(poolRef: Ref, options?: OpenPoolOptions): Promise<OpenedPool<Ref>>
  listPools(): PoolInfo[]
  deletePool(poolRef: string): void
  close(): void
  [Symbol.dispose](): void
}

export class Pool {
  info(): PoolInfo
  setDescription(description: PoolDescription): void
  feed<T>(message: Message<T>, options?: ForwardOptions<FeedOptions>): Promise<Message<T>>
  feed<T = unknown>(bytes: Uint8Array, options: BytesOptions<FeedOptions>): Promise<Message<T>>
  feed<T extends object>(value: T extends Uint8Array | Message ? never : T, options?: FeedOptions): Promise<Message<T>>
  fetch<T = unknown>(options?: ReadOptions): Promise<Reader<Message<T>>>
  follow<T = unknown>(options?: ReadOptions): Promise<Reader<Message<T>>>
  close(): void
  [Symbol.asyncDispose](): Promise<void>
}

export interface UdpWaitOptions {
  signal?: AbortSignal
}

export type UdpEvent<T = unknown> =
  | {
      kind: "frame"
      seq: bigint
      time: bigint
      payload: Buffer
      message: Message<T>
    }
  // "unknown" is reserved.
  | { kind: "skip"; first: bigint; last: bigint; reason: "unknown" | "oversized" | "retention" | "pressure" }
  | {
      kind: "progress"
      startSeq: bigint
      nextSeq: bigint
      endSeq: bigint | null
      terminal: boolean
    }

export class UdpClient {
  constructor(endpoint: string)
  openPool(poolName: string): UdpPool
  close(): void
  [Symbol.dispose](): void
}

export class UdpPool {
  feed(message: Message, options?: ForwardOptions<FeedOptions>): Promise<void>
  feed(bytes: Uint8Array, options: BytesOptions<FeedOptions>): Promise<void>
  feed<T extends object>(value: T extends Uint8Array | Message ? never : T, options?: FeedOptions): Promise<void>
  fetch<T = unknown>(options?: ReadOptions): Promise<UdpFollow<T>>
  follow<T = unknown>(options?: ReadOptions): Promise<UdpFollow<T>>
  close(): void
  [Symbol.asyncDispose](): Promise<void>
}

export class UdpFollow<T = unknown> implements Reader<Message<T>> {
  readonly finished: boolean
  nextEvent(timeoutMs?: number, options?: UdpWaitOptions): Promise<UdpEvent<T> | null>
  next(): Promise<IteratorResult<Message<T>, undefined>>
  read(options?: { timeoutMs?: number }): Promise<Message<T> | null>
  return(): Promise<IteratorResult<Message<T>, undefined>>
  events(options?: { signal?: AbortSignal }): AsyncGenerator<UdpEvent<T>, void, unknown>
  cancel(): void
  close(): void
  [Symbol.asyncDispose](): Promise<void>
  [Symbol.asyncIterator](): UdpFollow<T>
}

export interface RemotePool {
  info(): Promise<PoolInfo>
  setDescription(description: PoolDescription): Promise<void>
  feed<T>(message: Message<T>, options?: ForwardOptions<FeedOptions>): Promise<Message<T>>
  feed<T = unknown>(bytes: Uint8Array, options: BytesOptions<FeedOptions>): Promise<Message<T>>
  feed<T extends object>(value: T extends Uint8Array | Message ? never : T, options?: FeedOptions): Promise<Message<T>>
  [Symbol.asyncDispose](): Promise<void>
  fetch<T = unknown>(options?: ReadOptions): Promise<Reader<Message<T>>>
  follow<T = unknown>(options?: ReadOptions): Promise<Reader<Message<T>>>
}
