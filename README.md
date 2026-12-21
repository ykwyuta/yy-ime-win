# YY IME for Windows

物理キーボード向けの日本語 IME と、入力中に参照できる検索パネルです。Windows x64 用です。日本語入力には Windows の Text Services Framework（TSF）を使い、検索パネルは通知領域から開けます。

[Rust 版のビルド・導入手順](rust/README.md)も用意しています。

## 日本語入力

Windows の日本語キーボードに **YY IME** を追加して、**Win+Space** で選びます。Android 版と同じ Mozc 由来の辞書と、技術用語・作品・人名・地名の独自語彙が入っています。変換と学習は端末内で行います。

| キー | 操作 |
| --- | --- |
| ローマ字 | ひらがなを入力 |
| Space / Shift+Space | 漢字変換、候補を前後に移動 |
| Tab | 予測候補 |
| ↑ / ↓ | 変換候補を前後に移動 |
| Enter | 確定 |
| Esc | 変換を戻す、または入力中の文字を取り消す |
| F6 / F7 | ひらがな・カタカナ候補 |
| Ctrl+Space | 日本語入力・直接入力を切り替え |

## 検索パネル

他のアプリで **Ctrl+Alt+K** を押します。文字列を選択済みなら、対応するアプリから選択内容を取り込みます。通知領域の **YY IME** アイコンからも開けます。Esc で閉じます。

- **コマンド**。Linux と PowerShell を切り替え、コマンド名、別名、サブコマンド、オプション、その値と使用例を日本語で調べられます。候補を選んで入力欄に補完し、完成した1行をコピーまたは元のアプリに挿入できます。たとえば PowerShell で `Get-ChildItem -Re`、Linux で `git commit --am` を入力します。挿入ボタンは Enter を送信しません。
- **英単語**。内蔵辞書では一般語と PC・開発用語の品詞、意味、例文を確認できます。`written` などの活用形や `look up` などの熟語も検索できます。
- **定型文**。日英249組の例文をカテゴリから選べます。自分の定型文を登録したり、例文のプレースホルダーを編集して挿入したりできます。暗号化定型文は別の保管庫に保存できます。

選択範囲の取得には UI Automation を使います。取得できないアプリではパネルに文字を入力、または貼り付けて調べられます。挿入には通常のキー入力が使えるアプリが必要です。挿入を受け付けないアプリには、コピーして貼り付けられます。

## ビルド・登録

.NET 10 SDK、Visual Studio 2022 C++ Build Tools（MSVC x64/x86、Windows SDK）、Python 3 が必要です。

```powershell
.\build.ps1
.\out\desktop\YYIme.Desktop.exe
```

検索パネルだけを使う場合はここまでで起動できます。日本語 IME を追加するには、管理者として起動した **64 ビット PowerShell** で次を実行します。DLL と展開済み辞書を Program Files に配置し、TSF に登録します。

```powershell
.\tools\ime-registration.ps1 -Action Install
```

Windows の **設定 → 時刻と言語 → 言語と地域 → 日本語の言語のオプション → キーボードの追加** で **YY IME** を追加します。削除する場合はキーボード一覧で外した後、管理者 PowerShell で `.\tools\ime-registration.ps1 -Action Uninstall` を実行します。ファイルが使用中の場合はサインアウトしてから再実行します。

### 動作確認

```powershell
.\tools\build-native.ps1 -Architecture x64 -Check
.\tools\build-native.ps1 -Architecture x86 -Check
dotnet run --project tools/checks
```

ネイティブの確認では、ローマ字、文変換、部分変換、予測と、両ビット数の DLL の COM クラス生成を確かめます。デスクトップ側ではパイプを含むコマンド補完、英単語、例文、暗号化定型文の保存・解錠を確かめます。

### GitHub Actions

`master` へのプッシュと `master` を対象にするプルリクエストで、Windows 上のビルドとテストを実行します。C++/.NET 版と Rust 版の両方で、検索パネルと x64・x86 の IME DLL をビルドします。ワークフローは GitHub の Actions タブから手動でも実行できます。[Windows CI](.github/workflows/ci.yml)

## データの場所

- `assets/commands/` と `assets/phrases.txt` は Android 版から引き継いだデータです。`assets/words.tsv` には英単語の見出し、活用形・別表記、意味、例文をタブ区切りで記述します。
- `assets/dictionary.dat` と `assets/licenses.txt` は Android 版の変換辞書とライセンスです。辞書を更新したらビルドし直します。
- 通常の定型文は `%LOCALAPPDATA%\YY IME` に保存します。変換学習はユーザー別に保存し、パネルの「設定」から消去できます。
- 暗号化定型文の保管庫は、題名・カテゴリ・本文を AES-256-GCM で暗号化します。鍵の導出には PBKDF2-HMAC-SHA256 を使います。解錠後60秒、パネルを閉じたとき、または定型文タブから離れたときに施錠します。パスワードを忘れると復元できません。

## ライセンス

Android 版 YY IME を 2026年12月21日に Windows 向けに移植しました。Android 版の著作権表示と GPL-3.0-or-later を引き継ぎます。[ライセンス全文](LICENSE)と [Mozc などのライセンス表示](assets/licenses.txt)を同梱しています。
