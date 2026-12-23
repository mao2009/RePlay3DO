# RePlay3DO (日本語)

Pure Rust 製の 3DO エミュレーター - **初期 Alpha 版** (`v0.1.0-alpha.1`)。

RePlay3DO は完成したエミュレーターではなく、エミュレーション基盤です。
ARM60 (ARMv3) インタープリター、3DO バスとメモリマップ、MADAM/CLIO/DSP の
初期実装、光学メディア処理、ヘッドレス CLI、MCP サーバー、libretro コア、
最小 GUI を 1 つの Rust コア上に提供します。

> **Alpha 版の注意:** 互換性・エミュレーション精度は**保証されません**。
> DSP 命令実行、拡大・回転 CEL、CHD、CD-ROM の一部は未実装または部分実装です。
> 本ビルドで商用ゲームの起動を確認した実績はありません。

## 状態

| 領域 | 状態 |
|---|---|
| ARM60 CPU (ARMv3) | 実装済み・単体テストあり |
| バス・メモリマップ・ROM オーバーレイ | 実装済み |
| MADAM (VDL 表示・基本 CEL) | 部分実装 |
| CLIO (割り込み・タイマー・DSP 窓) | 部分実装 |
| DSP 命令実行 | インターフェースと DAC のみ（未対応は計数） |
| CUE/BIN・ISO・M3U・ZMD | 実装済み |
| CHD | 未接続（スタブ） |
| CD-ROM コマンド | 部分実装 |
| BIOS 読み込み | 実装済み（BIOS は同梱しない） |
| NVRAM・セーブステート | 実装済み |
| CLI / MCP / libretro / GUI | 実装済み（制限あり） |

## 使い方

```sh
cargo build --release
./target/release/replay3do --help

replay3do run --bios /path/to/panafz10.bin --disc game.cue --frames 600
replay3do inspect game.cue
replay3do verify --bios panafz10.bin --disc game.cue --json
replay3do mcp --bios panafz10.bin --disc game.cue
```

BIOS・ROM・ゲームデータは同梱していません。各自で用意してください。

ディスク交換ポリシーは `--swap-policy auto-reset|no-reset|manual-reset` で
選択できます。既定値 `auto-reset` は Opera による Psychic Detective 検証結果
（交換後に自動リセットし NVRAM から継続）を根拠にしています。全タイトルで
正しいとは断定していません。詳細は `COMPATIBILITY.md` を参照してください。

## ドキュメント

英語版が基本です: `README.md`, `ARCHITECTURE.md`, `BUILD.md`, `MCP.md`,
`COMPATIBILITY.md`, `KNOWN_ISSUES.md`, `CHANGELOG.md`。

## ライセンス

ライセンスは Owner の判断待ちで、まだ確定していません
（`LICENSE-NOTES.md` 参照）。確定するまで再配布しないでください。

## クレジット

公開 3DO 仕様および Opera/FreeDO の公開ソースを仕様参照として調査しました。
Opera/FreeDO のコードはコピーしていません。詳細は
`THIRD_PARTY_NOTICES.md` を参照してください。
