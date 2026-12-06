// pump.fun reads and unsigned instruction builders (spec §9.3, §9.4, §9.6).
// Everything here is read-only against the RPC; nothing signs.

import {
  OnlinePumpSdk,
  PUMP_SDK,
  bondingCurvePda,
  canonicalPumpPoolPda,
  getBuyTokenAmountFromSolAmount,
  getSellSolAmountFromTokenAmount,
  hasCoinCreatorMigratedToSharingConfig,
} from "@pump-fun/pump-sdk";
import { PUMP_AMM_SDK } from "@pump-fun/pump-sdk/swap";
import { TOKEN_2022_PROGRAM_ID, unpackMint } from "@solana/spl-token";
import { type Connection, PublicKey, type TransactionInstruction } from "@solana/web3.js";
import BN from "bn.js";
import { BadRequest, type WireInstruction, amount, pubkey, text, toWire } from "./wire.ts";

type Params = Record<string, unknown>;

const SOL_QUOTE = PublicKey.default; // a SOL-quoted curve stores the zero key

function wire(ixs: TransactionInstruction[]): { instructions: WireInstruction[] } {
  return { instructions: ixs.map(toWire) };
}

function bn(v: bigint): BN {
  return new BN(v.toString());
}

function slippagePct(p: Params): number {
  const v = p.slippage_pct ?? 1;
  if (typeof v !== "number" || !(v >= 0 && v <= 50)) throw new BadRequest("slippage_pct: 0..50");
  return v;
}

export class Pump {
  private readonly online: OnlinePumpSdk;
  private readonly conn: Connection;

  constructor(conn: Connection) {
    this.conn = conn;
    this.online = new OnlinePumpSdk(conn);
  }

  /** `create_v2`: a SOL-quoted Token-2022 coin with no holder rewards, no mayhem mode. */
  async create(p: Params) {
    const ix = await PUMP_SDK.createV2Instruction({
      mint: pubkey(p, "mint"),
      name: text(p, "name", 32),
      symbol: text(p, "symbol", 10),
      uri: text(p, "uri", 200),
      creator: pubkey(p, "creator"),
      user: pubkey(p, "user"),
      mayhemMode: false,
      holderReward: false,
    });
    return wire([ix]);
  }

  /** Rehearsal trades: a buy spending `quote_lamports`, fees included. */
  async buy(p: Params) {
    const mint = pubkey(p, "mint");
    const user = pubkey(p, "user");
    const solAmount = bn(amount(p, "quote_lamports"));
    const [global, feeConfig, state] = await Promise.all([
      this.online.fetchGlobal(),
      this.online.fetchFeeConfig(),
      this.online.fetchBuyState(mint, user, TOKEN_2022_PROGRAM_ID),
    ]);
    const tokens = getBuyTokenAmountFromSolAmount({
      global,
      feeConfig,
      mintSupply: state.bondingCurve.tokenTotalSupply,
      bondingCurve: state.bondingCurve,
      amount: solAmount,
      quoteMint: state.quoteMint,
    });
    const ixs = await PUMP_SDK.buyInstructions({
      global,
      bondingCurveAccountInfo: state.bondingCurveAccountInfo,
      bondingCurve: state.bondingCurve,
      associatedUserAccountInfo: state.associatedUserAccountInfo,
      mint,
      user,
      amount: tokens,
      solAmount,
      slippage: slippagePct(p),
      tokenProgram: TOKEN_2022_PROGRAM_ID,
    });
    return { ...wire(ixs), expected_tokens: tokens.toString() };
  }

  async sell(p: Params) {
    const mint = pubkey(p, "mint");
    const user = pubkey(p, "user");
    const tokens = bn(amount(p, "token_amount"));
    const [global, feeConfig, state] = await Promise.all([
      this.online.fetchGlobal(),
      this.online.fetchFeeConfig(),
      this.online.fetchSellState(mint, user, TOKEN_2022_PROGRAM_ID),
    ]);
    const sol = getSellSolAmountFromTokenAmount({
      global,
      feeConfig,
      mintSupply: state.bondingCurve.tokenTotalSupply,
      bondingCurve: state.bondingCurve,
      amount: tokens,
    });
    const ixs = await PUMP_SDK.sellInstructions({
      global,
      bondingCurveAccountInfo: state.bondingCurveAccountInfo,
      bondingCurve: state.bondingCurve,
      mint,
      user,
      amount: tokens,
      solAmount: sol,
      slippage: slippagePct(p),
      tokenProgram: TOKEN_2022_PROGRAM_ID,
      mayhemMode: state.bondingCurve.isMayhemMode,
    });
    return { ...wire(ixs), expected_lamports: sol.toString() };
  }

  /**
   * Reserves to price the coin from, in its current phase: the bonding curve's
   * virtual reserves, or after graduation the canonical PumpSwap pool
   * (quote vault balance + virtual quote reserves against the base vault).
   */
  async price(p: Params) {
    const mint = pubkey(p, "mint");
    const curveKey = bondingCurvePda(mint);
    const { context, value } = await this.conn.getMultipleAccountsInfoAndContext([curveKey, mint]);
    const [curveInfo, mintInfo] = value;
    if (!curveInfo || !mintInfo) throw new BadRequest("no pump.fun bonding curve for this mint");
    const curve = PUMP_SDK.decodeBondingCurve(curveInfo);
    const decimals = unpackMint(mint, mintInfo, mintInfo.owner).decimals;
    if (!curve.complete) {
      return {
        phase: "curve",
        source: `pump_curve:${curveKey.toBase58()}`,
        quote_reserve: curve.virtualQuoteReserves.toString(),
        base_reserve: curve.virtualTokenReserves.toString(),
        decimals,
        slot: context.slot,
      };
    }
    const poolKey = canonicalPumpPoolPda(mint);
    const poolInfo = await this.conn.getAccountInfo(poolKey);
    if (!poolInfo) {
      // Complete but not migrated yet (minutes at most on mainnet): the final
      // curve reserves are the last traded price.
      return {
        phase: "curve_complete",
        source: `pump_curve_final:${curveKey.toBase58()}`,
        quote_reserve: curve.virtualQuoteReserves.toString(),
        base_reserve: curve.virtualTokenReserves.toString(),
        decimals,
        slot: context.slot,
      };
    }
    const pool = PUMP_AMM_SDK.decodePool(poolInfo);
    const res = await this.conn.getMultipleParsedAccounts([pool.poolBaseTokenAccount, pool.poolQuoteTokenAccount]);
    const bal = (i: number): bigint => {
      const a = res.value[i];
      const parsed = a && "parsed" in a.data ? (a.data.parsed as { info: { tokenAmount: { amount: string } } }) : null;
      if (!parsed) throw new BadRequest("pool vault missing");
      return BigInt(parsed.info.tokenAmount.amount);
    };
    const quote = bal(1) + BigInt(pool.virtualQuoteReserves.toString());
    return {
      phase: "amm",
      source: `pumpswap_pool:${poolKey.toBase58()}`,
      quote_reserve: quote.toString(),
      base_reserve: bal(0).toString(),
      decimals,
      slot: res.context.slot,
    };
  }

  /**
   * Facts for `set-mainnet-ca` and config checks: is this a plain SOL-quoted
   * pump.fun coin whose creator fees go to the configured creator wallet?
   */
  async inspect(p: Params) {
    const mint = pubkey(p, "mint");
    const creator = pubkey(p, "creator");
    const [mintInfo, curveInfo] = await this.conn.getMultipleAccountsInfo([mint, bondingCurvePda(mint)]);
    const problems: string[] = [];
    if (!mintInfo) return { ok: false, problems: ["mint account does not exist on this cluster"] };
    let decimals: number | null = null;
    try {
      const m = unpackMint(mint, mintInfo, mintInfo.owner);
      decimals = m.decimals;
      if (m.freezeAuthority) problems.push("mint has a freeze authority");
    } catch {
      problems.push("not an SPL Token or Token-2022 mint");
    }
    if (!mintInfo.owner.equals(TOKEN_2022_PROGRAM_ID)) problems.push("not a Token-2022 (create_v2) mint");
    if (!curveInfo) {
      problems.push("no pump.fun bonding curve for this mint");
      return { ok: false, problems, decimals, token_program: mintInfo.owner.toBase58() };
    }
    const curve = PUMP_SDK.decodeBondingCurve(curveInfo);
    if (!curve.quoteMint.equals(SOL_QUOTE)) problems.push("coin is not SOL-quoted");
    if (curve.isHolderReward) problems.push("holder-rewards coin: creator fees go to holders");
    if (curve.isMayhemMode) problems.push("mayhem-mode coin");
    if (curve.isCashbackCoin) problems.push("cashback coin: creator fees go to buyers");
    if (!curve.creator.equals(creator)) problems.push(`creator is ${curve.creator.toBase58()}, not the configured creator wallet`);
    if (hasCoinCreatorMigratedToSharingConfig({ mint, creator: curve.creator })) {
      problems.push("creator fees are routed through a fee-sharing config");
    }
    return {
      ok: problems.length === 0,
      problems,
      decimals,
      token_program: mintInfo.owner.toBase58(),
      creator: curve.creator.toBase58(),
      complete: curve.complete,
    };
  }

  /** Every fee recipient the pump.fun Global lists (a local validator funds them). */
  async feeRecipients() {
    const g = await this.online.fetchGlobal();
    const out = new Set<string>();
    for (const [k, v] of Object.entries(g)) {
      if (!/recipient/i.test(k)) continue;
      for (const x of [v].flat()) if (x instanceof PublicKey && !x.equals(PublicKey.default)) out.add(x.toBase58());
    }
    return { recipients: [...out] };
  }

  /** Creator fees waiting for `creator`: the vaults plus un-swept buckets on the coin. */
  async pendingFees(p: Params) {
    const mint = pubkey(p, "mint");
    const creator = pubkey(p, "creator");
    const vaults = await this.online.getCreatorVaultBalanceBothPrograms(creator);
    const curveInfo = await this.conn.getAccountInfo(bondingCurvePda(mint));
    const bucket = curveInfo ? PUMP_SDK.decodeBondingCurve(curveInfo).creatorFee : new BN(0);
    return { vault_lamports: vaults.toString(), curve_bucket_lamports: bucket.toString() };
  }

  /**
   * Sweep the coin's creator buckets (curve, and the pool once graduated) into
   * the creator vaults, then collect both vaults into the creator wallet.
   * `payer` pays fees and any rent; the creator signs only as fee recipient.
   */
  async collect(p: Params) {
    const mint = pubkey(p, "mint");
    const creator = pubkey(p, "creator");
    const payer = pubkey(p, "payer");
    const ixs: TransactionInstruction[] = [];
    const curveInfo = await this.conn.getAccountInfo(bondingCurvePda(mint));
    if (curveInfo) {
      const curve = PUMP_SDK.decodeBondingCurve(curveInfo);
      if (!curve.creatorFee.isZero()) {
        ixs.push(
          await PUMP_SDK.sweepCreatorFeeInstruction({ payer, mint, creator: curve.creator, quoteMint: curve.quoteMint }),
        );
      }
      if (curve.complete) {
        const poolInfo = await this.conn.getAccountInfo(canonicalPumpPoolPda(mint));
        if (poolInfo) {
          const pool = PUMP_AMM_SDK.decodePool(poolInfo);
          if (!pool.creatorFees.isZero()) {
            ixs.push(
              await PUMP_SDK.sweepPoolCreatorFeeInstruction({
                payer,
                mint,
                coinCreator: pool.coinCreator,
                quoteMint: pool.quoteMint,
              }),
            );
          }
        }
      }
    }
    ixs.push(...(await this.online.collectCoinCreatorFeeInstructions(creator, payer)));
    return wire(ixs);
  }
}
