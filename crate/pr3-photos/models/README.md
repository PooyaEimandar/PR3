# Bundled OCR models

The two unmodified ONNX files are Robert Knight’s [Ocrs models](https://huggingface.co/robertknight/ocrs), distributed under [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). This applies to the weights. PR3's Rust implementation remains under the repository license.

They are the [upstream Ocrs example models](https://github.com/robertknight/ocrs/blob/main/ocrs/examples/download-models.sh) for detection and Latin text recognition. PR3 embeds the pinned copies at compile time for offline use. No app contacts the source bucket.

| File | Bytes | SHA-256 |
| --- | ---: | --- |
| [text-detection.onnx](https://ocrs-models.s3-accelerate.amazonaws.com/text-detection.onnx) | 2,499,479 | `a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe` |
| [text-recognition.onnx](https://ocrs-models.s3-accelerate.amazonaws.com/text-recognition.onnx) | 9,713,177 | `86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5` |

Run `shasum -a 256 *.onnx` in this directory to compare a checkout. The source URLs can change over time. Refreshing the models requires rechecking attribution, hashes, size, offline behavior and numeric recognition fixtures.
