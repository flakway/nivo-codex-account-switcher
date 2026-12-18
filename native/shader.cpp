// Build-time helper. No HLSL compiler is loaded by Nivo.
#include <d3dcompiler.h>
#include <stdio.h>
static const char source[]=R"(
cbuffer Window : register(b0) { float2 scale; float height; float pad; };
struct VSIn {float2 p:POSITION; float2 uv:TEXCOORD; float4 col:COLOR;};
struct PSIn {float4 p:SV_POSITION; float2 uv:TEXCOORD; float4 col:COLOR;};
PSIn vs(VSIn i) {
    PSIn o;
    o.p=float4(i.p*scale+float2(-1,1),0,1);
    o.uv=i.uv;
    o.col=i.col;
    return o;
}
Texture2D atlas:register(t0);
SamplerState linearSampler:register(s0);
float4 ps(PSIn i):SV_TARGET {
    float4 t=atlas.Sample(linearSampler,i.uv);
    t.rgb=lerp(t.rgb*12.92,1.055*pow(abs(t.rgb),1./2.4)-0.055,step(0.0031308,t.rgb));
    float4 c=t*i.col;
    float n=frac(52.9829189*frac(dot(float2(i.p.x,height-i.p.y),float2(0.06711056,0.00583715))));
    c.rgb+=(n-0.5)*0.95/255;
    return c;
}
)";
int main() {
    for(int i=0;i<2;i++){
        ID3DBlob *code=nullptr,*error=nullptr;
        if(FAILED(D3DCompile(source,sizeof(source)-1,nullptr,nullptr,nullptr,i?"ps":"vs",
                             i?"ps_4_0":"vs_4_0",D3DCOMPILE_OPTIMIZATION_LEVEL3,0,&code,&error))){
            if(error) fprintf(stderr,"%s\n",(char*)error->GetBufferPointer());
            return 1;
        }
        printf("static const unsigned char %s[]={",i?"ps":"vs");
        for(size_t j=0;j<code->GetBufferSize();j++) printf("%u,",((unsigned char*)code->GetBufferPointer())[j]);
        puts("};");
        code->Release();
    }
}
