#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <new>
#include <stdint.h>

#include "shaders.h"

struct Vertex { float x,y,u,v; uint32_t rgba; };
static_assert(sizeof(Vertex)==20);
template<class T> static void drop(T*& v) {if(v){v->Release();v=nullptr;}}
#define TRY(call) do {HRESULT r=(call); if(FAILED(r)) return r;} while(0)

// Single-window renderer. No COM objects are created in the tray process.
struct Hardware {
    HMODULE module;
    ID3D11Device *device;
    ID3D11DeviceContext *ctx;
    IDXGISwapChain *swap;
    ID3D11RenderTargetView *view;
    ID3D11Texture2D *target, *atlas;
    ID3D11ShaderResourceView *texture;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *layout;
    ID3D11BlendState *blend;
    ID3D11SamplerState *sampler;
    ID3D11RasterizerState *raster;
    ID3D11Buffer *vb,*ib,*constants;
    UINT vcap,icap,w,h;

    HRESULT init(HWND hwnd, D3D_DRIVER_TYPE driver) {
        // Only the UI loads Direct3D.
        module = LoadLibraryExW(L"d3d11.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!module) return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
        auto create = reinterpret_cast<decltype(&D3D11CreateDeviceAndSwapChain)>(
            GetProcAddress(module, "D3D11CreateDeviceAndSwapChain"));
        if (!create) return HRESULT_FROM_WIN32(ERROR_PROC_NOT_FOUND);
        DXGI_SWAP_CHAIN_DESC desc={};
        desc.BufferDesc.Format=DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count=1;
        desc.BufferUsage=DXGI_USAGE_RENDER_TARGET_OUTPUT;
        desc.BufferCount=2;
        desc.OutputWindow=hwnd;
        desc.Windowed=TRUE;
        desc.SwapEffect=DXGI_SWAP_EFFECT_FLIP_DISCARD;
        TRY(create(nullptr,driver,nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,nullptr,0,D3D11_SDK_VERSION,&desc,&swap,&device,nullptr,&ctx));
        IDXGIFactory *factory=nullptr;
        if(SUCCEEDED(swap->GetParent(__uuidof(IDXGIFactory),(void**)&factory))){
            factory->MakeWindowAssociation(hwnd,DXGI_MWA_NO_ALT_ENTER);
            factory->Release();
        }
        TRY(device->CreateVertexShader(vs,sizeof(vs),nullptr,&vertex));
        TRY(device->CreatePixelShader(ps,sizeof(ps),nullptr,&pixel));
        D3D11_INPUT_ELEMENT_DESC fields[]={
            {"POSITION",0,DXGI_FORMAT_R32G32_FLOAT,0,0,D3D11_INPUT_PER_VERTEX_DATA,0},
            {"TEXCOORD",0,DXGI_FORMAT_R32G32_FLOAT,0,8,D3D11_INPUT_PER_VERTEX_DATA,0},
            {"COLOR",0,DXGI_FORMAT_R8G8B8A8_UNORM,0,16,D3D11_INPUT_PER_VERTEX_DATA,0}
        };
        TRY(device->CreateInputLayout(fields,3,vs,sizeof(vs),&layout));
        D3D11_BLEND_DESC b={};
        b.RenderTarget[0]={TRUE,D3D11_BLEND_ONE,D3D11_BLEND_INV_SRC_ALPHA,D3D11_BLEND_OP_ADD,
                           D3D11_BLEND_INV_DEST_ALPHA,D3D11_BLEND_ONE,D3D11_BLEND_OP_ADD,15};
        TRY(device->CreateBlendState(&b,&blend));
        D3D11_SAMPLER_DESC s={};
        s.Filter=D3D11_FILTER_MIN_MAG_MIP_LINEAR;
        s.AddressU=s.AddressV=s.AddressW=D3D11_TEXTURE_ADDRESS_CLAMP;
        s.ComparisonFunc=D3D11_COMPARISON_NEVER;
        TRY(device->CreateSamplerState(&s,&sampler));
        D3D11_RASTERIZER_DESC rs={};
        rs.FillMode=D3D11_FILL_SOLID;rs.CullMode=D3D11_CULL_NONE;
        rs.ScissorEnable=rs.DepthClipEnable=TRUE;
        TRY(device->CreateRasterizerState(&rs,&raster));
        D3D11_BUFFER_DESC cb={};
        cb.ByteWidth=16;cb.BindFlags=D3D11_BIND_CONSTANT_BUFFER;
        return device->CreateBuffer(&cb,nullptr,&constants);
    }
    HRESULT upload(const void *data,UINT bytes,UINT kind,ID3D11Buffer*& buffer,UINT& cap) {
        if(!buffer||bytes>cap){
            drop(buffer);
            D3D11_BUFFER_DESC d={};
            cap=d.ByteWidth=bytes+4096;
            d.Usage=D3D11_USAGE_DYNAMIC;
            d.BindFlags=kind;d.CPUAccessFlags=D3D11_CPU_ACCESS_WRITE;
            TRY(device->CreateBuffer(&d,nullptr,&buffer));
        }
        D3D11_MAPPED_SUBRESOURCE m;
        TRY(ctx->Map(buffer,0,D3D11_MAP_WRITE_DISCARD,0,&m));
        memcpy(m.pData,data,bytes);
        ctx->Unmap(buffer,0);
        return S_OK;
    }
    HRESULT update(const void *data,UINT x,UINT y,UINT width,UINT height,bool full) {
        if(full){
            drop(texture);drop(atlas);
            D3D11_TEXTURE2D_DESC d={};
            d.Width=width;d.Height=height;d.MipLevels=d.ArraySize=d.SampleDesc.Count=1;
            d.Format=DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
            d.BindFlags=D3D11_BIND_SHADER_RESOURCE;
            TRY(device->CreateTexture2D(&d,nullptr,&atlas));
            TRY(device->CreateShaderResourceView(atlas,nullptr,&texture));
        }
        if(!atlas)return E_FAIL;
        D3D11_BOX box={x,y,0,x+width,y+height,1};
        ctx->UpdateSubresource(atlas,0,&box,data,width*4,0);
        return S_OK;
    }
    HRESULT begin(UINT width,UINT height,float dpi) {
        if(w!=width||h!=height){
            ctx->OMSetRenderTargets(0,nullptr,nullptr);
            drop(view);drop(target);
            TRY(swap->ResizeBuffers(0,width,height,DXGI_FORMAT_UNKNOWN,0));
            TRY(swap->GetBuffer(0,__uuidof(ID3D11Texture2D),(void**)&target));
            TRY(device->CreateRenderTargetView(target,nullptr,&view));
            w=width;h=height;
        }
        const float clear[4]={0,0,0,1};
        ctx->ClearRenderTargetView(view,clear);
        ctx->OMSetRenderTargets(1,&view,nullptr);
        ctx->OMSetBlendState(blend,nullptr,0xffffffff);
        D3D11_VIEWPORT vp={0,0,(float)w,(float)h,0,1};
        ctx->RSSetViewports(1,&vp);ctx->RSSetState(raster);
        const float dims[]={2*dpi/w,-2*dpi/h,(float)h,0};
        ctx->UpdateSubresource(constants,0,nullptr,dims,0,0);
        ctx->VSSetConstantBuffers(0,1,&constants);ctx->PSSetConstantBuffers(0,1,&constants);
        ctx->VSSetShader(vertex,nullptr,0);ctx->PSSetShader(pixel,nullptr,0);
        ctx->PSSetSamplers(0,1,&sampler);ctx->PSSetShaderResources(0,1,&texture);
        ctx->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ctx->IASetInputLayout(layout);
        return S_OK;
    }
    HRESULT draw(const Vertex* v,UINT nv,const UINT* idx,UINT ni,RECT clip) {
        TRY(upload(v,nv*sizeof(Vertex),D3D11_BIND_VERTEX_BUFFER,vb,vcap));
        TRY(upload(idx,ni*4,D3D11_BIND_INDEX_BUFFER,ib,icap));
        UINT stride=sizeof(Vertex),offset=0;
        ctx->IASetVertexBuffers(0,1,&vb,&stride,&offset);
        ctx->IASetIndexBuffer(ib,DXGI_FORMAT_R32_UINT,0);
        ctx->RSSetScissorRects(1,&clip);
        ctx->DrawIndexed(ni,0,0);
        return S_OK;
    }
    HRESULT read(uint8_t *pixels){
        D3D11_TEXTURE2D_DESC desc;
        target->GetDesc(&desc);
        desc.Usage=D3D11_USAGE_STAGING;desc.BindFlags=0;desc.MiscFlags=0;desc.CPUAccessFlags=D3D11_CPU_ACCESS_READ;
        ID3D11Texture2D *tmp=nullptr;
        TRY(device->CreateTexture2D(&desc,nullptr,&tmp));
        ctx->CopyResource(tmp,target);
        D3D11_MAPPED_SUBRESOURCE m;
        HRESULT result=ctx->Map(tmp,0,D3D11_MAP_READ,0,&m);
        if(SUCCEEDED(result)){
            for(UINT y=0;y<h;y++)memcpy(pixels+4*w*y,(uint8_t*)m.pData+y*m.RowPitch,4*w);
            ctx->Unmap(tmp,0);
        }
        tmp->Release();
        return result;
    }
    void destroy(){
        if(ctx)ctx->ClearState();
        drop(constants);drop(vb);drop(ib);drop(view);drop(target);drop(texture);drop(atlas);
        drop(vertex);drop(pixel);drop(layout);drop(blend);drop(sampler);drop(raster);
        drop(swap);
        if(ctx)ctx->Flush();
        drop(ctx);drop(device);
        if(module)FreeLibrary(module);
    }
};


extern "C" void renderer_drop(Hardware *p) {
    if (p) {
        p->destroy();
        p->~Hardware();
        free(p);
    }
}
extern "C" HRESULT renderer_new(HWND hwnd, int warp, Hardware **out) {
    auto memory = calloc(1, sizeof(Hardware));
    if (!memory) return E_OUTOFMEMORY;
    auto p = new(memory) Hardware{};
    HRESULT hr = p->init(hwnd, warp ? D3D_DRIVER_TYPE_WARP : D3D_DRIVER_TYPE_HARDWARE);
    if (FAILED(hr)) {
        renderer_drop(p);
        return hr;
    }
    *out = p;
    return S_OK;
}
extern "C" HRESULT renderer_update(Hardware *p,const uint32_t *data,UINT x,UINT y,UINT w,UINT h,int full){
    return p->update(data,x,y,w,h,full);
}
extern "C" HRESULT renderer_begin(Hardware *p,UINT w,UINT h,float dpi){
    return p->begin(w,h,dpi);
}
extern "C" HRESULT renderer_draw(Hardware *p,const Vertex *v,UINT nv,const UINT *idx,UINT ni,int l,int t,int r,int b){
    return p->draw(v,nv,idx,ni,{l,t,r,b});
}
extern "C" HRESULT renderer_present(Hardware *p,uint8_t *pixels){
    if(pixels){TRY(p->read(pixels));}
    return p->swap->Present(1,0);
}
