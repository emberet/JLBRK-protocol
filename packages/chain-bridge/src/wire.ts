// Wire format shared with crates/jlbrk-chain (bridge.rs). Instructions cross
// the boundary unsigned; the Rust side checks programs and signers, then signs.

import { PublicKey, type TransactionInstruction } from "@solana/web3.js";

export interface WireMeta {
  pubkey: string;
  is_signer: boolean;
  is_writable: boolean;
}

export interface WireInstruction {
  program_id: string;
  accounts: WireMeta[];
  /** base64 */
  data: string;
}

export function toWire(ix: TransactionInstruction): WireInstruction {
  return {
    program_id: ix.programId.toBase58(),
    accounts: ix.keys.map((k) => ({
      pubkey: k.pubkey.toBase58(),
      is_signer: k.isSigner,
      is_writable: k.isWritable,
    })),
    data: Buffer.from(ix.data).toString("base64"),
  };
}

export class BadRequest extends Error {}

export function pubkey(params: Record<string, unknown>, name: string): PublicKey {
  const v = params[name];
  if (typeof v !== "string") throw new BadRequest(`${name}: expected a base58 public key`);
  try {
    return new PublicKey(v);
  } catch {
    throw new BadRequest(`${name}: not a valid public key`);
  }
}

/** A non-negative integer carried as a decimal string (u64 does not fit a JS number). */
export function amount(params: Record<string, unknown>, name: string): bigint {
  const v = params[name];
  if (typeof v !== "string" || !/^\d{1,20}$/.test(v)) throw new BadRequest(`${name}: expected a decimal string`);
  const n = BigInt(v);
  if (n > 0xffff_ffff_ffff_ffffn) throw new BadRequest(`${name}: above u64`);
  return n;
}

export function text(params: Record<string, unknown>, name: string, max: number): string {
  const v = params[name];
  if (typeof v !== "string" || v.length === 0 || v.length > max) throw new BadRequest(`${name}: 1..${max} characters`);
  return v;
}
