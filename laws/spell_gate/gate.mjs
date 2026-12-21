function word_to_u32(w) {
  let x = 0;
  for (let i = 0; w.$ === "WCon"; i++) {
    x |= Number(w.head) << i;
    w = w.tail;
  }
  return x >>> 0;
}

function u32_to_word(x) {
  let w = {$: "WNil"};
  for (let i = 31; i >= 0; i--) {
    w = {$: "WCon", head: ((x >>> i) & 1) === 1, tail: w};
  }
  return w;
}

function cmp_new(a, b) {
  return {$: a < b ? "LT" : a === b ? "EQ" : "GT"};
}

function tup_new(a, b) {
  return {$: "Tuple", fst: a, snd: b};
}

function nat_divmod(a, b) {
  return tup_new(b && Math.trunc(a / b), b ? a % b : a);
}

function nat_chk(n) {
  if (n > 281474976710655) {
    throw "bend: a Nat past the largest immediate 2^48-1";
  }
  return n;
}

function nat_in(n) {
  if (!Number.isInteger(n) || n < 0 || n > 2 ** 53) {
    throw "bend: expected a Nat host number: an integer from 0 to 2^53";
  }
  return n;
}

function f32_show(x) {
  let s = "nan";
  for (let p = 1; x === x && p <= 9 && f32_round(s) !== x; p += 1) {
    s = String(Number(x.toExponential(p - 1)));
  }
  return (Object.is(x, -0) ? "-0" : s).replace("Infinity", "inf");
}

function f32_bits(x) {
  return new Uint32Array(new Float32Array([x]).buffer)[0];
}

function f32_from_bits(u) {
  return new Float32Array(new Uint32Array([u]).buffer)[0];
}

function f32_read(s) {
  const re = /^[\t\n\v\f\r ]*[+-]?((\d+(?:\.\d*)?|\.\d+)(e[+-]?\d+)?|inf(inity)?|nan)$/i;
  return re.test(s) ? {$: "Some", value: f32_round(
    s.replace(/inf\w*/i, "Infinity"))} : {$: "None"};
}

const f32_round = function f32_round(s) {
  const d = Number(s);
  const a = Math.abs(d);
  const f = Math.fround(a);
  const g = 2 * a - Math.min(f, 2 ** 128);
  if (g === f || Math.fround(g) !== g || g === Infinity) {
    return Math.sign(d) * f;
  }
  let k = 0;
  while (a * 2 ** k % 1 !== 0) {
    k += 1;
  }
  const [, i, r, e] = /(\d*)\.?(\d*)(?:e([+-]?\d+))?$/i.exec(s);
  const n = Number(e ?? 0) - r.length;
  const x = BigInt(i + r) * 2n ** BigInt(k) * 10n ** BigInt(Math.max(n, 0));
  const y = BigInt(a * 2 ** k) * 10n ** BigInt(Math.max(-n, 0));
  return Math.sign(d) * (x === y || x > y !== g > f ? f : g);
};

const char_new = function char_new(c) {
  return c < 55296 ? String.fromCharCode(c) : c >= 57344 && c <= 1114111 ? String.fromCodePoint(c) : String.fromCharCode(56320, c >>> 22, c >>> 11 & 2047, c & 2047);
};

function char_len(s, at = 0) {
  const c = s.codePointAt(at);
  return c === 0xDC00 ? 4 : c > 0xFFFF ? 2 : 1;
}

function char_code(s) {
  return s.length < 4 ? s.codePointAt(0)
    : (s.charCodeAt(1) << 22 | s.charCodeAt(2) << 11 | s.charCodeAt(3)) >>> 0;
}

function string_contains(s, p) {
  // A match starts at a Char, not inside a packed U32 code.
  for (let at = 0; at <= s.length; at += char_len(s, at)) {
    if (s.startsWith(p, at)) {
      return true;
    }
  }
  return false;
}

function str_out(s) {
  return s.replace(/\uDC00[^]{3}/gu, "\uFFFD");
}

function str_in(s) {
  return s.replace(/\p{Cs}/gu, "\uFFFD");
}

// Array
// =====

function array_new(d, v, lgs) {
  if (d > 31 - lgs) {
    throw "bend: an array past the deepest block class 31 (depth + log2 words per cell)";
  }
  return Array(2 ** d).fill(v);
}

function array_node(a, b) {
  if (a.length !== b.length) {
    throw "bend: runtime fail-stop";
  }
  return a.concat(b);
}

function array_swap(a, i, v) {
  const old = a[i &= a.length - 1];
  a[i] = v;
  return tup_new(a, old);
}

// Run
// ===

function run_tail(f, x) {
  return {$: "$JMP", f: f.j?.f === f ? f.j : f, x};
}

function run_clo(j) {
  const f = (x) => run_loop(j(x));
  f.j = j;
  j.f = f;
  return f;
}

function run_loop(r) {
  while (r !== null && typeof r === "object" && r.$ === "$JMP") {
    r = r.f(r.x);
  }
  return r;
}

function run_lib(f, n) {
  return (...a) => a.length < n ? run_lib((...b) => f(...a, ...b), n - a.length)
    : run_loop(f(...a));
}

// Effect
// ======

const $0eff = Object.create(null);
const io_file_append = new Set();

function io_eff(k, run) {
  if (arguments.length > 2) {
    throw new Error("bend: " + k + " takes no need: an effect that waits parks itself");
  }
  if (k in $0eff) {
    throw new Error("bend: two effects register " + k);
  }
  $0eff[k] = run;
}
// Program
// =======

function $honesty(_s_0) {
  const _h_0 = _s_0["honesty"];
  return _h_0;
}

function $phase(_s_0) {
  const _p_0 = _s_0["phase"];
  return _p_0;
}

function $phase_is_usable(_p_0) {
  if (_p_0.$ === "Delivered") {
    return true;
  } else if (_p_0.$ === "Degraded") {
    return true;
  } else if (_p_0.$ === "Running") {
    return false;
  } else if (_p_0.$ === "Retry") {
    return false;
  } else {
    return false;
  }
}

function $is_usable(_s_0) {
  return $phase_is_usable($$phase(_s_0));
}

function $new_cast(_manifest_0, _strict_models_0, _require_clean_sample_0, _max_bounces_0) {
  return {$: "CastSt", "manifest": _manifest_0, "covered": 0, "not_covered": 0, "findings": 0, "bad_quotes": 0, "honesty": {$: "Primary"}, "strict_models": _strict_models_0, "require_clean_sample": _require_clean_sample_0, "verifier": {$: "VNotRun"}, "bounces": 0, "max_bounces": _max_bounces_0, "phase": {$: "Running"}};
}

function $with_honesty(_s_0, _h_0) {
  const _m_0 = _s_0["manifest"];
  const _cov_0 = _s_0["covered"];
  const _nc_0 = _s_0["not_covered"];
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _b_0 = _s_0["bounces"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": _b_0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_strict_honesty(_s_0, _sm_0, _h_0) {
  const _m_0 = _s_0["manifest"];
  const _cov_0 = _s_0["covered"];
  const _nc_0 = _s_0["not_covered"];
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _b_0 = _s_0["bounces"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": _b_0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_empty_manifest(_s_0) {
  const _cov_0 = _s_0["covered"];
  const _nc_0 = _s_0["not_covered"];
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _b_0 = _s_0["bounces"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": 0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": _b_0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_missing_coverage(_s_0, _m_0, _cov_0, _nc_0) {
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": 0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_bad_quotes_ready(_s_0, _bq_0) {
  const _f_0 = _s_0["findings"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": 1, "covered": 1, "not_covered": 0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": 0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_findings_unverified(_s_0, _f_0, _v_0) {
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": 1, "covered": 1, "not_covered": 0, "findings": _f_0, "bad_quotes": 0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": 0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_empty_missing_clean(_s_0, _v_0) {
  const _sm_0 = _s_0["strict_models"];
  const _mb_0 = _s_0["max_bounces"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": 1, "covered": 1, "not_covered": 0, "findings": 0, "bad_quotes": 0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": true, "verifier": _v_0, "bounces": 0, "max_bounces": _mb_0, "phase": _p_0};
}

function $with_clean_bounces(_s_0, _b_0, _mb_0) {
  const _cov_0 = _s_0["covered"];
  const _nc_0 = _s_0["not_covered"];
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const _v_0 = _s_0["verifier"];
  const _p_0 = _s_0["phase"];
  return {$: "CastSt", "manifest": 1, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": {$: "Primary"}, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": _v_0, "bounces": _b_0, "max_bounces": _mb_0, "phase": _p_0};
}

function $spotless_ready_cast(_m_0, _f_0) {
  return {$: "CastSt", "manifest": _m_0, "covered": _m_0, "not_covered": 0, "findings": _f_0, "bad_quotes": 0, "honesty": {$: "Primary"}, "strict_models": true, "require_clean_sample": true, "verifier": {$: "VPassed", "sampled": 1, "clean_sampled": 0}, "bounces": 0, "max_bounces": 1, "phase": {$: "Running"}};
}

function $fallback_ready_cast(_m_0, _f_0) {
  return {$: "CastSt", "manifest": _m_0, "covered": _m_0, "not_covered": 0, "findings": _f_0, "bad_quotes": 0, "honesty": {$: "DisclosedFallback"}, "strict_models": true, "require_clean_sample": true, "verifier": {$: "VPassed", "sampled": 1, "clean_sampled": 0}, "bounces": 0, "max_bounces": 1, "phase": {$: "Running"}};
}

function $partial_ready_cast(_cov_0, _nc_0, _f_0) {
  return {$: "CastSt", "manifest": nat_chk(_cov_0 + _nc_0), "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": 0, "honesty": {$: "Primary"}, "strict_models": true, "require_clean_sample": true, "verifier": {$: "VPassed", "sampled": 1, "clean_sampled": 0}, "bounces": 0, "max_bounces": 1, "phase": {$: "Running"}};
}

function $merge_honesty(_cur_0, _next_0) {
  if (_cur_0.$ === "SilentFallback") {
    if (_next_0.$ === "SilentFallback") {
      return {$: "SilentFallback"};
    } else if (_next_0.$ === "Unverifiable") {
      return {$: "SilentFallback"};
    } else if (_next_0.$ === "DisclosedFallback") {
      return {$: "SilentFallback"};
    } else {
      return {$: "SilentFallback"};
    }
  } else if (_cur_0.$ === "Unverifiable") {
    if (_next_0.$ === "SilentFallback") {
      return {$: "SilentFallback"};
    } else if (_next_0.$ === "Unverifiable") {
      return {$: "Unverifiable"};
    } else if (_next_0.$ === "DisclosedFallback") {
      return {$: "Unverifiable"};
    } else {
      return {$: "Unverifiable"};
    }
  } else if (_cur_0.$ === "DisclosedFallback") {
    if (_next_0.$ === "SilentFallback") {
      return {$: "SilentFallback"};
    } else if (_next_0.$ === "Unverifiable") {
      return {$: "Unverifiable"};
    } else if (_next_0.$ === "DisclosedFallback") {
      return {$: "DisclosedFallback"};
    } else {
      return {$: "DisclosedFallback"};
    }
  } else {
    if (_next_0.$ === "SilentFallback") {
      return {$: "SilentFallback"};
    } else if (_next_0.$ === "Unverifiable") {
      return {$: "Unverifiable"};
    } else if (_next_0.$ === "DisclosedFallback") {
      return {$: "DisclosedFallback"};
    } else {
      return {$: "Primary"};
    }
  }
}

function $is_pos(_n_0) {
  if (_n_0 == 0) {
    return false;
  } else {
    return true;
  }
}

function $verifier_passed_ok(_findings_0, _require_clean_0, _sampled_0, _clean_sampled_0) {
  if (_findings_0 == 0) {
    if (!_require_clean_0) {
      return true;
    } else {
      return $is_pos(_clean_sampled_0);
    }
  } else {
    return $is_pos(_sampled_0);
  }
}

function $verifier_ok(_v_0, _findings_0, _require_clean_0) {
  if (_v_0.$ === "VNotRun") {
    return false;
  } else if (_v_0.$ === "VFailed") {
    return false;
  } else {
    const _sampled_0 = _v_0["sampled"];
    const _clean_sampled_0 = _v_0["clean_sampled"];
    return $verifier_passed_ok(_findings_0, _require_clean_0, _sampled_0, _clean_sampled_0);
  }
}

function $deliver_final(_h_0, _nc_0) {
  if (_h_0.$ === "Primary") {
    if (_nc_0 == 0) {
      return {$: "Delivered"};
    } else {
      return {$: "Degraded"};
    }
  } else {
    return {$: "Degraded"};
  }
}

function $deliver_after_verifier(_ok_0, _h_0, _nc_0) {
  if (!_ok_0) {
    return {$: "Retry", "reason": {$: "RetryVerify"}};
  } else {
    return $deliver_final(_h_0, _nc_0);
  }
}

function $deliver_after_quotes(_bq_0, _v_0, _f_0, _rcs_0, _h_0, _nc_0) {
  if (_bq_0 == 0) {
    return $deliver_after_verifier($$verifier_ok(_v_0, _f_0, _rcs_0), _h_0, _nc_0);
  } else {
    return {$: "Retry", "reason": {$: "RetryQuotes"}};
  }
}

function $deliver_after_coverage(_cov_ok_0, _bq_0, _v_0, _f_0, _rcs_0, _h_0, _nc_0) {
  if (!_cov_ok_0) {
    return {$: "Retry", "reason": {$: "RetryCoverage"}};
  } else {
    return $deliver_after_quotes(_bq_0, _v_0, _f_0, _rcs_0, _h_0, _nc_0);
  }
}

function $deliver_after_bounces(_over_0, _m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _h_0) {
  if (_over_0) {
    return {$: "Refused", "reason": {$: "RBounceLimit"}};
  } else {
    return $deliver_after_coverage($$Nat_is_eq(nat_chk(_cov_0 + _nc_0), _m_0), _bq_0, _v_0, _f_0, _rcs_0, _h_0, _nc_0);
  }
}

function $deliver_after_manifest(_m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _b_0, _mb_0, _h_0) {
  if (_m_0 == 0) {
    return {$: "Refused", "reason": {$: "REmptyManifest"}};
  } else {
    return $deliver_after_bounces($$Nat_is_gt(_b_0, _mb_0), _m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _h_0);
  }
}

function $deliver_phase(_m_0, _cov_0, _nc_0, _f_0, _bq_0, _h_0, _sm_0, _rcs_0, _v_0, _b_0, _mb_0) {
  if (_h_0.$ === "SilentFallback") {
    return {$: "Refused", "reason": {$: "RSilentFallback"}};
  } else if (_h_0.$ === "Unverifiable") {
    if (_sm_0) {
      return {$: "Refused", "reason": {$: "RUnverifiable"}};
    } else {
      return $deliver_after_manifest(_m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _b_0, _mb_0, {$: "Unverifiable"});
    }
  } else if (_h_0.$ === "Primary") {
    return $deliver_after_manifest(_m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _b_0, _mb_0, {$: "Primary"});
  } else {
    return $deliver_after_manifest(_m_0, _cov_0, _nc_0, _bq_0, _v_0, _f_0, _rcs_0, _b_0, _mb_0, {$: "DisclosedFallback"});
  }
}

function $step_worker(_m_0, _cov_0, _nc_0, _f_0, _bq_0, _h_0, _sm_0, _rcs_0, _b_0, _mb_0, _w_cov_0, _w_h_0, _w_f_0, _w_bq_0) {
  if (_w_cov_0) {
    return {$: "CastSt", "manifest": _m_0, "covered": nat_chk(_cov_0 + 1), "not_covered": _nc_0, "findings": nat_chk(_f_0 + _w_f_0), "bad_quotes": nat_chk(_bq_0 + _w_bq_0), "honesty": $$merge_honesty(_h_0, _w_h_0), "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": {$: "VNotRun"}, "bounces": _b_0, "max_bounces": _mb_0, "phase": {$: "Running"}};
  } else {
    return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": nat_chk(_nc_0 + 1), "findings": nat_chk(_f_0 + _w_f_0), "bad_quotes": nat_chk(_bq_0 + _w_bq_0), "honesty": $$merge_honesty(_h_0, _w_h_0), "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": {$: "VNotRun"}, "bounces": _b_0, "max_bounces": _mb_0, "phase": {$: "Running"}};
  }
}

function $step(_s_0, _e_0) {
  const _m_0 = _s_0["manifest"];
  const _cov_0 = _s_0["covered"];
  const _nc_0 = _s_0["not_covered"];
  const _f_0 = _s_0["findings"];
  const _bq_0 = _s_0["bad_quotes"];
  const _h_0 = _s_0["honesty"];
  const _sm_0 = _s_0["strict_models"];
  const _rcs_0 = _s_0["require_clean_sample"];
  const __0 = _s_0["verifier"];
  const _b_0 = _s_0["bounces"];
  const _mb_0 = _s_0["max_bounces"];
  if (_e_0.$ === "EvWorker") {
    const _w_cov_0 = _e_0["covered"];
    const _w_h_0 = _e_0["honesty"];
    const _w_f_0 = _e_0["findings"];
    const _w_bq_0 = _e_0["bad_quotes"];
    return $step_worker(_m_0, _cov_0, _nc_0, _f_0, _bq_0, _h_0, _sm_0, _rcs_0, _b_0, _mb_0, _w_cov_0, _w_h_0, _w_f_0, _w_bq_0);
  } else if (_e_0.$ === "EvResolveQuotes") {
    const _fixed_0 = _e_0["fixed"];
    const _dropped_0 = _e_0["dropped_findings"];
    return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": (_f_0 < _dropped_0 ? 0 : _f_0 - _dropped_0), "bad_quotes": (_bq_0 < _fixed_0 ? 0 : _bq_0 - _fixed_0), "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": {$: "VNotRun"}, "bounces": _b_0, "max_bounces": _mb_0, "phase": {$: "Running"}};
  } else if (_e_0.$ === "EvVerifyPass") {
    const _sampled_0 = _e_0["sampled"];
    const _clean_sampled_0 = _e_0["clean_sampled"];
    return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": {$: "VPassed", "sampled": _sampled_0, "clean_sampled": _clean_sampled_0}, "bounces": _b_0, "max_bounces": _mb_0, "phase": {$: "Running"}};
  } else if (_e_0.$ === "EvVerifyFail") {
    return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": {$: "VFailed"}, "bounces": nat_chk(_b_0 + 1), "max_bounces": _mb_0, "phase": {$: "Running"}};
  } else {
    return {$: "CastSt", "manifest": _m_0, "covered": _cov_0, "not_covered": _nc_0, "findings": _f_0, "bad_quotes": _bq_0, "honesty": _h_0, "strict_models": _sm_0, "require_clean_sample": _rcs_0, "verifier": __0, "bounces": _b_0, "max_bounces": _mb_0, "phase": $$deliver_phase(_m_0, _cov_0, _nc_0, _f_0, _bq_0, _h_0, _sm_0, _rcs_0, __0, _b_0, _mb_0)};
  }
}

function $eval_metrics(_rec_cmp_0, _fp_cmp_0) {
  if (_rec_cmp_0.$ === "LT") {
    if (_fp_cmp_0.$ === "LT") {
      return {$: "Escalate"};
    } else if (_fp_cmp_0.$ === "EQ") {
      return {$: "Block"};
    } else {
      return {$: "Block"};
    }
  } else if (_rec_cmp_0.$ === "EQ") {
    if (_fp_cmp_0.$ === "LT") {
      return {$: "Allow"};
    } else if (_fp_cmp_0.$ === "EQ") {
      return {$: "Allow"};
    } else {
      return {$: "Block"};
    }
  } else {
    if (_fp_cmp_0.$ === "LT") {
      return {$: "Allow"};
    } else if (_fp_cmp_0.$ === "EQ") {
      return {$: "Allow"};
    } else {
      return {$: "Escalate"};
    }
  }
}

function $eval_with_trials(_enough_0, _recall_bp_0, _base_recall_bp_0, _fp_0, _base_fp_0) {
  if (!_enough_0) {
    return {$: "RetryEval"};
  } else {
    return $eval_metrics(cmp_new(_recall_bp_0, _base_recall_bp_0), cmp_new(_fp_0, _base_fp_0));
  }
}

function $eval_decide(_fidelity_ok_0, _coverage_ok_0, _fallback_ok_0, _trials_0, _min_trials_0, _recall_bp_0, _base_recall_bp_0, _fp_0, _base_fp_0) {
  if (_fidelity_ok_0) {
    if (_coverage_ok_0) {
      if (_fallback_ok_0) {
        if (_trials_0 == 0) {
          return {$: "RetryEval"};
        } else {
          return $eval_with_trials($$Nat_is_ge(_trials_0, _min_trials_0), _recall_bp_0, _base_recall_bp_0, _fp_0, _base_fp_0);
        }
      } else {
        return {$: "Block"};
      }
    } else {
      return {$: "Block"};
    }
  } else {
    return {$: "Block"};
  }
}

function $Nat_is_eq(_a_0, _b_0) {
  return $Cmp_is_eq(cmp_new(_a_0, _b_0));
}

function $Nat_is_gt(_a_0, _b_0) {
  return $Cmp_is_gt(cmp_new(_a_0, _b_0));
}

function $Nat_is_ge(_a_0, _b_0) {
  return $Cmp_is_ge(cmp_new(_a_0, _b_0));
}

function $Cmp_is_eq(_c_0) {
  if (_c_0.$ === "EQ") {
    return true;
  } else {
    return false;
  }
}

function $Cmp_is_gt(_c_0) {
  if (_c_0.$ === "GT") {
    return true;
  } else {
    return false;
  }
}

function $Cmp_is_ge(_c_0) {
  if (_c_0.$ === "LT") {
    return false;
  } else {
    return true;
  }
}

const $$phase = $phase;
const $$verifier_ok = $verifier_ok;
const $$Nat_is_eq = $Nat_is_eq;
const $$Nat_is_gt = $Nat_is_gt;
const $$merge_honesty = $merge_honesty;
const $$deliver_phase = $deliver_phase;
const $$Nat_is_ge = $Nat_is_ge;export default {
  "honesty": run_lib((a0) => run_loop($honesty(a0)), 1),
  "phase": run_lib((a0) => run_loop($phase(a0)), 1),
  "phase_is_usable": run_lib((a0) => run_loop($phase_is_usable(a0)), 1),
  "is_usable": run_lib((a0) => run_loop($is_usable(a0)), 1),
  "new_cast": run_lib((a0,a1,a2,a3) => run_loop($new_cast(nat_in(a0),a1,a2,nat_in(a3))), 4),
  "with_honesty": run_lib((a0,a1) => run_loop($with_honesty(a0,a1)), 2),
  "with_strict_honesty": run_lib((a0,a1,a2) => run_loop($with_strict_honesty(a0,a1,a2)), 3),
  "with_empty_manifest": run_lib((a0) => run_loop($with_empty_manifest(a0)), 1),
  "with_missing_coverage": run_lib((a0,a1,a2,a3) => run_loop($with_missing_coverage(a0,nat_in(a1),nat_in(a2),nat_in(a3))), 4),
  "with_bad_quotes_ready": run_lib((a0,a1) => run_loop($with_bad_quotes_ready(a0,nat_in(a1))), 2),
  "with_findings_unverified": run_lib((a0,a1,a2) => run_loop($with_findings_unverified(a0,nat_in(a1),a2)), 3),
  "with_empty_missing_clean": run_lib((a0,a1) => run_loop($with_empty_missing_clean(a0,a1)), 2),
  "with_clean_bounces": run_lib((a0,a1,a2) => run_loop($with_clean_bounces(a0,nat_in(a1),nat_in(a2))), 3),
  "spotless_ready_cast": run_lib((a0,a1) => run_loop($spotless_ready_cast(nat_in(a0),nat_in(a1))), 2),
  "fallback_ready_cast": run_lib((a0,a1) => run_loop($fallback_ready_cast(nat_in(a0),nat_in(a1))), 2),
  "partial_ready_cast": run_lib((a0,a1,a2) => run_loop($partial_ready_cast(nat_in(a0),nat_in(a1),nat_in(a2))), 3),
  "merge_honesty": run_lib((a0,a1) => run_loop($merge_honesty(a0,a1)), 2),
  "is_pos": run_lib((a0) => run_loop($is_pos(nat_in(a0))), 1),
  "verifier_passed_ok": run_lib((a0,a1,a2,a3) => run_loop($verifier_passed_ok(nat_in(a0),a1,nat_in(a2),nat_in(a3))), 4),
  "verifier_ok": run_lib((a0,a1,a2) => run_loop($verifier_ok(a0,nat_in(a1),a2)), 3),
  "deliver_final": run_lib((a0,a1) => run_loop($deliver_final(a0,nat_in(a1))), 2),
  "deliver_after_verifier": run_lib((a0,a1,a2) => run_loop($deliver_after_verifier(a0,a1,nat_in(a2))), 3),
  "deliver_after_quotes": run_lib((a0,a1,a2,a3,a4,a5) => run_loop($deliver_after_quotes(nat_in(a0),a1,nat_in(a2),a3,a4,nat_in(a5))), 6),
  "deliver_after_coverage": run_lib((a0,a1,a2,a3,a4,a5,a6) => run_loop($deliver_after_coverage(a0,nat_in(a1),a2,nat_in(a3),a4,a5,nat_in(a6))), 7),
  "deliver_after_bounces": run_lib((a0,a1,a2,a3,a4,a5,a6,a7,a8) => run_loop($deliver_after_bounces(a0,nat_in(a1),nat_in(a2),nat_in(a3),nat_in(a4),a5,nat_in(a6),a7,a8)), 9),
  "deliver_after_manifest": run_lib((a0,a1,a2,a3,a4,a5,a6,a7,a8,a9) => run_loop($deliver_after_manifest(nat_in(a0),nat_in(a1),nat_in(a2),nat_in(a3),a4,nat_in(a5),a6,nat_in(a7),nat_in(a8),a9)), 10),
  "deliver_phase": run_lib((a0,a1,a2,a3,a4,a5,a6,a7,a8,a9,a10) => run_loop($deliver_phase(nat_in(a0),nat_in(a1),nat_in(a2),nat_in(a3),nat_in(a4),a5,a6,a7,a8,nat_in(a9),nat_in(a10))), 11),
  "step_worker": run_lib((a0,a1,a2,a3,a4,a5,a6,a7,a8,a9,a10,a11,a12,a13) => run_loop($step_worker(nat_in(a0),nat_in(a1),nat_in(a2),nat_in(a3),nat_in(a4),a5,a6,a7,nat_in(a8),nat_in(a9),a10,a11,nat_in(a12),nat_in(a13))), 14),
  "step": run_lib((a0,a1) => run_loop($step(a0,a1)), 2),
  "eval_metrics": run_lib((a0,a1) => run_loop($eval_metrics(a0,a1)), 2),
  "eval_with_trials": run_lib((a0,a1,a2,a3,a4) => run_loop($eval_with_trials(a0,nat_in(a1),nat_in(a2),nat_in(a3),nat_in(a4))), 5),
  "eval_decide": run_lib((a0,a1,a2,a3,a4,a5,a6,a7,a8) => run_loop($eval_decide(a0,a1,a2,nat_in(a3),nat_in(a4),nat_in(a5),nat_in(a6),nat_in(a7),nat_in(a8))), 9),
};
