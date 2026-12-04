# Linux 開発コンテナー

VS Code に Dev Containers 拡張機能をインストールし、このリポジトリを開いて **Dev Containers: Reopen in Container** を実行します。イメージや設定を更新した後は **Dev Containers: Rebuild Container** を使います。

この PC の手順に従って Docker または wslc を選びます。wslc を使う場合の VS Code ユーザー設定例です。

```json
{
  "dev.containers.dockerPath": "wslc",
  "dev.containers.copyGitConfig": false,
  "dev.containers.mountWaylandSocket": false
}
```

[コンテナー定義](devcontainer.json)・[検証手順](../docs/testing.md)
