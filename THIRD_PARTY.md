# 图阅 CAD 的许可与第三方组件

图阅 CAD 自有代码、构建脚本和文档使用随附的 [MIT 许可](LICENSE)。第三方代码、文档、字体和示例素材各自保留原许可。本项目的 MIT 声明不改变第三方材料的授权条件。

## 依赖与源码位置

- [依赖清单](DEPENDENCIES.md)列出锁定的软件包名称、版本和上游声明的许可证。锁定清单包含不同平台和编译期间使用的依赖。相应的发布包校验值记录在源码根目录的 `Cargo.lock` 中。
- DWG / DXF 读写采用未修改的 [acadrust 0.6.9](https://crates.io/crates/acadrust/0.6.9)，其许可证为 [MPL-2.0](https://www.mozilla.org/en-US/MPL/2.0/)。在离线源码包和 Windows 发行包中，`sources/acadrust-0.6.9.crate` 是原始源代码归档，可按 gzip 压缩的 tar 文件解包。对应的许可文本和上游第三方声明在 `licenses/acadrust-0.6.9/`，其中包含 ACadSharp 的贡献说明。也可从 [crates.io 获取该版本源包](https://crates.io/api/v1/crates/acadrust/0.6.9/download)。
- 合并免安装 ZIP 中上述路径以「第三方」目录为起点。离线源码包另有 `vendor/`，包含按版本分隔的 Rust 依赖源码、上游测试资料和示例。每个目录保留 Cargo 的文件摘要。Rust 工具链的许可资料在 `licenses/rust/`。
- 公开 Git 源码不内嵌依赖目录。需要完整的离线归档时，请按构建指南使用 `cargo vendor --versioned-dirs`，同时保留随包许可、版权说明及原始源包。

## 分发时保留的资料

分发源码、编译程序或合并 ZIP 时，请保留图阅 CAD 的许可和依赖的适用声明。修改受 MPL 覆盖的文件后对外分发时，请提供相应版本的受覆盖源码，并更新源码位置及随附说明。可参阅 [Mozilla 的 MPL 2.0 常见问题](https://www.mozilla.org/en-US/MPL/2.0/FAQ/)。

本项目不捆绑 AutoCAD、天正、CAD 快速看图、ODA SDK、Revit 或商业字体。文中产品名用于说明文件兼容性和用户可选择的外部操作，相关产品与商标归各自权利人所有。
