# Windows バックエンドの由来と変更

[gpui-pre-windows 0.3.15](Cargo.toml.orig) を基にしています。[Apache-2.0](LICENSE-APACHE)。上流の Zed コミットは `a36d4850f3c087bfef8a3552e2e15d72d97efdf4`、取得した crates.io アーカイブの SHA-256 は `b0613af77cece0b3ed9086a77a4f799010ff9f0ce2be32766e5eea738a7c1858` です。

Surtitle では UI Automation の破棄、映像と UI の合成、所有ウィンドウのダイアログ、ディスプレイ変更通知、認証情報ポインターの扱いを変更しています。
