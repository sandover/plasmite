import type { CreatePoolOptions, Message, OpenPoolOptions, PoolInfo, RemotePool } from "./types";

declare const byteViewType: unique symbol

export interface BytesView extends Iterable<number> {
  readonly [byteViewType]: true
  readonly length: number
  readonly [index: number]: number
}
export type View<T> = T extends Uint8Array ? BytesView
  : T extends object ? { readonly [K in keyof T]: View<T[K]> } : T
export type Native<T> = T extends Message<infer D>
  ? { seq: number; time: bigint; meta: { tags: string[]; sender?: string; source?: string }; data: Native<View<D>> }
  : T extends BytesView ? Uint8Array
  : T extends Uint8Array ? T
  : T extends object ? { -readonly [K in keyof T]: Native<T[K]> } : T
/** Build independent mutable containers from a message, a field, or a supported scalar. */
export function toNative<T>(value: T): Native<T>
/** Format a message, a field, or a scalar, preserving exact stored integer digits. */
export function toJson(value: unknown): string

export interface RemoteClientOptions {
  token?: string
}

export type RemotePoolInfo = PoolInfo

export class RemoteClient {
  constructor(baseUrl: string, options?: RemoteClientOptions)
  baseUrl: URL
  token: string | null
  withToken(token: string): RemoteClient
  createPool(pool: string, options?: number | bigint | CreatePoolOptions): Promise<RemotePool>
  openPool(pool: string, options?: OpenPoolOptions): Promise<RemotePool>
  poolInfo(pool: string): Promise<RemotePoolInfo>
  listPools(): Promise<PoolInfo[]>
  deletePool(pool: string): Promise<void>
}

/** Read an immutable view of one field in the encoded message. */
export function field<T, K extends keyof T & string>(message: Message<T>, name: K): View<T[K]> | undefined
export function field(message: Message, name: string): unknown
