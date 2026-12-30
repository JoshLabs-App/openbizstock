#!/usr/bin/env python3
"""OpenBizStock 分层检查：fast=改动触发快速层，release=发布前完整，nightly=只查当天变更。
没修改不重复检查：fast 按文件变更映射到对应检查；无变更直接跳过。"""
import subprocess, sys, time, pathlib, re
ROOT = pathlib.Path(__file__).resolve().parent.parent
def run(cmd):
    t=time.time(); r=subprocess.run(cmd,shell=True,cwd=ROOT,capture_output=True,text=True)
    print(f"[{'绿' if r.returncode==0 else '红'}] {cmd}  {time.time()-t:.1f}s")
    if r.returncode: print((r.stdout+r.stderr)[-2000:])
    return r.returncode==0
def page_contract():
    s=(ROOT/"crates/stock-server/assets/admin.html").read_text()
    bans=["还能答应","没走完","卖得慢","现在能卖","已打开","等你确认","API Key","令牌","租户"]
    bad=[b for b in bans if b in s]
    need=["AI 自动化","问 AI","同系列 AI 自动化软件","可承诺库存","AI 助理","AI 档案记忆","客户档案",".blk .u{font-size:11px;background:var(--brand)","version.json","ob-free","直接打字回答","obParse"]
    miss=[n for n in need if n not in s]
    ver=re.findall(r"0\.1\.\d+",s)
    ok=not bad and not miss and len(set(ver))==1
    print(f"[{'绿' if ok else '红'}] 页面契约 禁词={bad} 缺失={miss} 版本={set(ver)}")
    return ok
def changed():
    r=subprocess.run("git diff --name-only HEAD 2>/dev/null; git status --porcelain 2>/dev/null | cut -c4-",
                     shell=True,cwd=ROOT,capture_output=True,text=True)
    return [l for l in r.stdout.splitlines() if l.strip()]
def main():
    layer=sys.argv[1] if len(sys.argv)>1 else "fast"
    t0=time.time(); ok=True
    if layer=="fast":
        ch=changed()
        if not ch: print("无变更，跳过检查（省积分）"); return 0
        print("变更文件:",ch)
        if any(f.endswith(".rs") or f.endswith("Cargo.toml") for f in ch):
            ok&=run("cargo test --workspace --quiet")
        if any("admin.html" in f or f.startswith("site/") for f in ch):
            ok&=page_contract()
    elif layer=="release":
        ok&=run("cargo fmt --all --check")
        ok&=run("cargo clippy --workspace --all-targets --quiet -- -D warnings")
        ok&=run("cargo test --workspace --quiet")  # 流水只追加/占用守恒/经销商价拆单/MCP提议确认全覆盖
        ok&=page_contract()
        ok&=run("bash scripts/check-deps.sh")
    elif layer=="nightly":
        r=subprocess.run("git log --since='24 hours ago' --name-only --pretty=format: 2>/dev/null",
                         shell=True,cwd=ROOT,capture_output=True,text=True)
        ch=[l for l in r.stdout.splitlines() if l.strip()]
        if not ch: print("当天无变更，夜间跳过"); return 0
        print("当天变更:",sorted(set(ch)))
        ok&=run("cargo test --workspace --quiet"); ok&=page_contract()
    print(f"{layer} 层总耗时 {time.time()-t0:.1f}s 结果={'绿' if ok else '红'}")
    return 0 if ok else 1
if __name__=="__main__": sys.exit(main())
