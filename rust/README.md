# YY IME for Windows（Rust 版）

Rust で実装した日本語 IME と検索パネルです。既存の Windows 版と別の名前で登録でき、同じ変換辞書、コマンドカタログ、英単語辞書と日英例文を使います。

- **日本語入力**。ローマ字、かな漢字変換、部分変換、予測、変換学習が使えます。Space で変換、Tab で予測、↑／↓で候補移動、Enter で確定、Esc で取り消し、F6／F7 でひらがな・カタカナ、Ctrl+Space で直接入力と日本語入力を切り替えます。
- **検索パネル**。通知領域、または **Ctrl+Alt+K** で開きます。既存版などがそのキーを使用中なら **Ctrl+Alt+J** を使い、パネルの上部に登録結果を表示します。Linux・PowerShell のコマンドと英単語を検索できます。コマンドの候補を選んで1行を補完し、コピーまたは元のアプリに挿入できます。
- **定型文**。日本語・英語の例文とユーザー定型文をカテゴリから選べます。選んだ例文を編集してからコピーや挿入ができます。パスワードで暗号化した保管庫も利用できます。

パネルで選択文字列を取り込むには、入力先のアプリが UI Automation の選択範囲取得に対応している必要があります。パネルに直接入力して検索することもできます。

## ビルド

Windows x64、Rust 1.92 以降、Visual Studio 2022 C++ Build Tools（MSVC x64/x86 と Windows SDK）、Python 3 が必要です。

```powershell
rustup target add i686-pc-windows-msvc
.\rust\build.ps1
.\out\rust\panel\yy-ime-panel.exe
```

パネルは単体で起動できます。日本語 IME を登録する場合は、管理者権限の 64 ビット PowerShell で次を実行します。

```powershell
.\tools\ime-registration.ps1 -Action Install -Rust
```

Windows の **設定 → 時刻と言語 → 言語と地域 → 日本語の言語のオプション → キーボードの追加** で **YY IME (Rust)** を追加し、**Win+Space** で切り替えます。登録スクリプトで 64 ビットと32ビットの DLL を登録します。削除するにはキーボード一覧で項目を外し、`.\tools\ime-registration.ps1 -Action Uninstall -Rust` を実行します。ファイルが使用中の場合はサインアウトしてから再実行します。

## Microsoft Defender に隔離される場合

C++/.NET 版と Rust 版は同じ IME の動作(全アプリへの読み込み、キー入力の処理、レジストリへの登録)をします。Defender は言語名だけで判定しているわけではなく、ファイルの特徴、配布実績(評価)、署名などを総合して判定します。自分でビルドした未署名の DLL には配布実績がなく、ビルドごとにハッシュも変わります。Rust の DLL は標準ライブラリを静的に含むため C++ 版とコードの特徴が異なり、同じ機能でも判定が分かれることがあります。

ビルドでは、辞書を読み取り専用だけでマップし、バージョン情報を埋め込み、CRT を静的リンクし、未使用コードを減らしています。これらで誤検知が必ずなくなるわけではありません。隔離されたときは次の順に対応します。

1. **検出名を確認する**。Windows セキュリティの「保護の履歴」を開くか、次を実行します。末尾が `!ml` の検出名は機械学習による判定です。

   ```powershell
   .\tools\check-defender.ps1 -Path .\out\rust\ime\x64\yy_ime_rust.dll, .\out\rust\ime\x86\yy_ime_rust.dll
   ```

2. **Microsoft に誤検知として報告する**。自分でビルドした DLL を [Microsoft Security Intelligence](https://www.microsoft.com/wdsi/filesubmission) に「Software developer」として送ります。検出名と定義のバージョンも記入します。判定が変わったら Defender の定義を更新します。再ビルドしてハッシュが変わると、再び検出されることがあります。
3. **配布するなら署名する**。信頼された認証局のコード署名証明書を証明書ストアに入れ、`.\rust\build.ps1 -CertificateThumbprint <拇印>` でビルドすると、DLL とパネルにタイムスタンプ付きで署名します。同じ発行元で署名を続けると評価を蓄積できます。自己署名証明書では評価の改善は期待できません。

x86 の DLL だけが隔離される場合は、解決するまで x64 だけを登録できます。64 ビットアプリでは通常どおり使えますが、32 ビットアプリでは使えません。

```powershell
.\tools\ime-registration.ps1 -Action Install -Rust -X64Only
```

Defender の無効化やフォルダー全体の除外は勧めません。出所を確認できる自分のビルドだけを「保護の履歴」から個別に許可してください。

## 保存先・確認

- 通常の定型文と保管庫は `%LOCALAPPDATA%\YY IME Rust` に保存されます。保管庫はパスワードから導出した鍵で暗号化します。パネルを閉じるか、定型文画面を離れるか、解錠から60秒経つと施錠します。
- 変換学習はユーザー別に保存し、パネルの「設定」から消去できます。
- 変換と辞書の確認、TSF の COM クラス生成、保管庫の保存・解錠は `cargo test --manifest-path rust/Cargo.toml --workspace --release --locked` で実行できます。

ソースは GNU General Public License v3 以降の条件で提供します。[ライセンス全文](../LICENSE)と [辞書などの著作権表示](../assets/licenses.txt)を参照してください。
