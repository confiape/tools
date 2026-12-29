// Cada modelo va fijado a una revisión y a su hash.
pub static WHISPER_LARGE: Model = Model {
    file: "ggml-large-v3-turbo-q5_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-large-v3-turbo-q5_0.bin",
    size: 574041195,
    sha256: "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
};
pub static WHISPER_SMALL: Model = Model {
    file: "ggml-small.en-q5_1.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small.en-q5_1.bin",
    size: 190098681,
    sha256: "bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30",
};
pub static VAD: Model = Model {
    file: "ggml-silero-v6.2.0.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
    size: 885098,
    sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
};
pub static OPUS: [Model; 5] = [
Model {
    file: "opus-en-es/model.bin",
    url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/model.bin",
    size: 242678621,
    sha256: "bd11ca371fb16da7e9a79602d472c16e339af94d8f71a9927a118a781726a11e",
},
Model {
    file: "opus-en-es/config.json",
    url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/config.json",
    size: 266,
    sha256: "6bbca4937a83db5052caba2af3fe3ffbed7304c9e23c6b2bbf2dc360e937930f",
},
Model {
    file: "opus-en-es/shared_vocabulary.json",
    url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/shared_vocabulary.json",
    size: 1058959,
    sha256: "c7a6f1e3f43c2bff87035785f00792c3daeb079272263e4f5715b720c3269065",
},
Model {
    file: "opus-en-es/source.spm",
    url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/source.spm",
    size: 804235,
    sha256: "b1763341d3a71262ed5aacc3f8287d3c3c2f2ae82295e11d03aea80879c98009",
},
Model {
    file: "opus-en-es/target.spm",
    url: "https://huggingface.co/CristianRojaas/opus-mt-tc-big-en-es-ct2-int8/resolve/e0286eb9e04e953265a7c1f45562f7ee8d77a18c/target.spm",
    size: 824118,
    sha256: "c70086dcac73d9c759cca0b5f195a073033906dcd29433d6c5fe74e66b2cc8da",
},
];
