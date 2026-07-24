# dirj

`ls` の代わりにディレクトリの中身を JSON で列挙する CLI。追加でローカル常駐デーモンを立てると、
任意のディレクトリをリアルタイム監視して変更を Server-Sent Events (SSE) で配信できる。
WSL 上のプロジェクトを Windows 側アプリから覗くようなユースケース(例: 複数プロジェクトをタブで
開くツールがファイルツリーの変化を検知したい)を想定している。

## インストール / ビルド

```sh
cargo build --release
# ./target/release/dirj が生成される(実行環境のglibcに依存)。PATH の通ったところに置く。
```

### 静的リンクビルド(配布用)

配布先の distro / glibc バージョンに依存しない完全静的バイナリが必要な場合は musl ターゲットでビルドする。
本プロジェクトは OpenSSL 等の C 依存ライブラリを一切使わない(TLSなし)ため、追加のツールチェイン
(`musl-gcc`等)なしでそのままビルドできる。

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
# ./target/x86_64-unknown-linux-musl/release/dirj (static-pie, 外部ライブラリ依存なし)
ldd ./target/x86_64-unknown-linux-musl/release/dirj   # => "statically linked" になるはず
```

バージョンは `dirj --version`(出力: `dirj X.Y.Z`)、またはデーモン起動後に `GET /health`
(出力: `{"version":"X.Y.Z"}`、機械可読なのでこちらを推奨)で取得できる。

## 1. 一発モード: `dirj [PATH]`

指定ディレクトリの中身を JSON 配列として標準出力に書き出して終了する。デーモンなしで使える。

```sh
dirj                  # カレントディレクトリを列挙
dirj /path/to/dir     # 指定ディレクトリを列挙
dirj --all            # ドットファイルも含める
dirj --pretty         # 整形して出力(デフォルトは1行のコンパクトJSON)
```

### オプション

| オプション | 説明 | デフォルト |
|---|---|---|
| `PATH` (位置引数) | 列挙するディレクトリ | カレントディレクトリ |
| `-a`, `--all` | ドットファイル(隠しファイル)を含める | 含めない |
| `--pretty` | 整形されたJSONを出力 | コンパクトな1行JSON |

### 出力形式

ディレクトリ直下のエントリの配列。再帰はしない(サブディレクトリは `is_dir: true` の1エントリとして出るのみ)。

```json
[
  {
    "name": "Cargo.toml",
    "path": "./Cargo.toml",
    "is_dir": false,
    "is_symlink": false,
    "size": 445,
    "modified": "2026-07-23T23:21:32.124749990Z",
    "mode": 33188
  }
]
```

| フィールド | 型 | 説明 |
|---|---|---|
| `name` | string | ファイル/ディレクトリ名 |
| `path` | string | 呼び出し時に指定したPATHを起点とした相対/絶対パス |
| `is_dir` | bool | ディレクトリかどうか(シンボリックリンクは参照先で判定) |
| `is_symlink` | bool | シンボリックリンクかどうか |
| `size` | number | バイト数(シンボリックリンクは参照先のサイズ、参照先が壊れている場合はリンク自体のサイズ) |
| `modified` | string \| null | 更新日時(RFC3339, UTC)。取得できない環境では `null` |
| `mode` | number | Unixパーミッションビット(`st_mode`)。Unix環境のみ存在するフィールド |

## 2. 常駐デーモンモード: `dirj daemon`

```sh
dirj daemon               # 127.0.0.1:7878 で起動
dirj daemon --port 9000   # ポートを指定
```

**1プロセス1ディレクトリではなく、1つのデーモンで任意個のディレクトリを同時に監視できる。**
どのディレクトリを見るかはリクエストごとに `path` クエリパラメータで指定する。同じパスを複数のクライアントが
同時に監視しても、内部で使う OS レベルのファイル監視は1つに共有される(無駄なリソース消費を避ける)。
最後の購読者が切断してから数秒後(現状5秒間隔でスイープ)に、そのパスの監視は自動的に破棄される。

デーモンは `127.0.0.1` のみにバインドする(外部ネットワークには公開されない)。

### 多重起動について

既に同じポートでデーモンが起動している状態で `dirj daemon` を実行すると、エラーにせず
`dirj daemon already running on http://127.0.0.1:<port>` と表示して正常終了(exit code 0)する。
そのため、クライアント側は「とりあえず `dirj daemon` を起動しておく」という呼び方をしても安全。
毎回空いているポートを探す必要はない。

**推奨運用:** クライアント(Windowsアプリ等)が固定ポートへの接続を試み、失敗したら
`wsl.exe -e dirj daemon` を実行してからリトライする、というオンデマンド起動でよい。

### 停止方法

`SIGTERM`(通常の`kill <pid>`)を送るとgraceful shutdownする。新規接続の受付を止め、
接続中のSSEクライアント(`/watch`)には明示的にストリームを終了させて正常にコネクションを閉じてから
プロセスが終了する。`POST /shutdown`のような停止用HTTPエンドポイントは提供していない
(認証なしのHTTPエンドポイントで停止できてしまうことを避けるため)。

バイナリ差し替えを伴うアップデート手順の例:
```sh
kill -TERM <daemonのpid>   # 接続中クライアントに影響を与えつつ穏当に終了
# 新バイナリで差し替え(unlink→書き込み。実行中バイナリへの直接上書きはETXTBSYで失敗するため)
dirj daemon &               # 再起動
```

### エンドポイント

#### `GET /health`

`{"version":"0.1.0"}` のようなJSONを返す。生存確認とバージョン確認を1回のHTTPリクエストで済ませたい
場合に使う。

#### `GET /list?path=<dir>&all=<bool>`

指定ディレクトリの中身を一発でJSON配列として返す(一発モードと同じ形式)。

| クエリパラメータ | 必須 | 説明 |
|---|---|---|
| `path` | ✅ | 列挙するディレクトリの絶対パス |
| `all` | - | `true` でドットファイルも含める(デフォルト `false`) |

```sh
curl "http://127.0.0.1:7878/list?path=/home/user/project&all=true"
```

#### `GET /watch?path=<dir>&recursive=<bool>` (SSE)

指定ディレクトリの変更をリアルタイムに配信するSSEストリーム。**接続の生存期間がそのまま監視の
生存期間になる**(明示的なセッション作成/削除APIはない)。クライアントが接続を切れば監視も終わる。

| クエリパラメータ | 必須 | 説明 |
|---|---|---|
| `path` | ✅ | 監視するディレクトリの絶対パス |
| `recursive` | - | `true` でサブディレクトリも再帰的に監視(デフォルト `true`) |

接続すると、まず現在の全件スナップショットを表す `sync` イベントが1件送られ、以後は変更が起きるたびに
`create` / `modify` / `remove` イベントが送られる。**`sync` のスコープは `recursive` と一致する**
(`recursive=true` ならサブディレクトリ配下も含めたフラットな全件リスト、`false` ならルート直下のみ)。
差分イベントの到達範囲もこの `recursive` 設定に従う。

**`/watch` には `all` パラメータが無く、`sync` のエントリ・差分イベントとも常にドットファイル(隠しファイル)
を含む。**(`/list` はデフォルトでドットファイルを除外するのと対照的なので注意。ドットファイルを除外したい
場合はクライアント側で `name` が `.` で始まるものをフィルタすること。)

```sh
curl -N "http://127.0.0.1:7878/watch?path=/home/user/project"
```

```
data: {"event":"sync","path":"/home/user/project","entries":[{...}, {...}]}

data: {"event":"create","path":"/home/user/project/newfile.txt","entry":{...}}

data: {"event":"modify","path":"/home/user/project/newfile.txt","entry":{...}}

data: {"event":"remove","path":"/home/user/project/oldfile.txt","entry":null}
```

| フィールド | 説明 |
|---|---|
| `event` | `"sync"` \| `"create"` \| `"modify"` \| `"remove"` |
| `path` | 変更されたファイル/ディレクトリの絶対パス(`sync`の場合は監視対象ルートのパス) |
| `entries` | `sync` イベントのみ。`recursive`設定に従ったフラットな全件リスト(`dirj [PATH]` と同じ形式の配列。ネストしたツリー構造ではなく、各要素が自分の絶対パスを持つ) |
| `entry` | `create`/`modify` イベントのみ。変更されたエントリの詳細。`remove` では `null` |

#### rename の扱い

ファイル/ディレクトリの rename (`mv`) は、単一の `rename` イベントとしてではなく
**`remove`(旧パス) 1件 + `create`(新パス) 1件のペア**として届く。既存の3イベント種別
(`create`/`modify`/`remove`)だけでクライアントが取りこぼしなく処理できるようにするための設計。

同一パスに対して短時間に複数イベント(例: `echo > file` で `create` の直後に `modify` が届く、など)
が届くことは inotify の性質上普通にある。クライアント側は同じ `entry` を再度受け取っても問題ないよう
**冪等に**(最新の状態で単純に上書きする形で)処理することを推奨する。

#### クライアント実装の指針: 接続直後のタイムアウト

デーモン再起動などの過渡期に接続すると、WSL2 の localhost ポートフォワードが一時的に宙吊りになり、
エラーにも切断にもならず**無データのまま接続だけが張られた状態でhangする**ことがある(dirj自体の
バグではなくポートフォワードの過渡状態によるもの)。クライアント側では「接続後 N 秒以内に最初の
`sync` イベントが来なければ、その接続を切って再接続する」というタイムアウトを実装しておくと安全。

### 動作例: WSL上でよく使う起動確認込みのシェル関数(参考)

```sh
dirj_ensure_daemon() {
  curl -s -o /dev/null "http://127.0.0.1:7878/list?path=." || dirj daemon &
}
```

## 既知の制限 / 今後の検討事項

- `node_modules` / `.git` / `target` 等の除外パターン指定はまだ無い。実プロジェクトを
  `recursive=true` で監視すると、これらも無条件に監視対象になり inotify watch数やイベント量が
  膨らみうる。将来的に `exclude` クエリパラメータ等での対応を検討中。
- 現状 `/watch` に再接続時の「切断中に来たイベントのリプレイ」機能はない(再接続すると新しい `sync`
  スナップショットから再開する)。カーソルやシーケンス番号は無い。
- 認証はない。ローカル(`127.0.0.1`)専用の前提。
- 再帰的な `sync`/`list_dir_recursive` はシンボリックリンクのディレクトリを辿らない(循環参照防止のため)。
